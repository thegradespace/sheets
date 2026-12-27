//! Copies of unsaved workbooks, so a crash or a force quit loses at most the last few seconds
//! (desktop hosts only). A changed workbook is written to the app's own folder about every ten
//! seconds, on a worker thread; saving or closing it removes the copy. After a run that ended
//! without closing its workbooks, the next start opens them again, unsaved, each still knowing
//! the file it came from.
//!
//! A copy holds the bytes Save would write as `.xlsx` (JSON for a workbook kept in that format),
//! so it keeps what a save keeps, parts of an Excel file Sheets doesn't model included.
//!
//! Each run has a folder of its own under the host's, with a lock file held while it lasts, so a
//! second copy of the app never takes a running one's work. Nothing is written until the host
//! calls [`Session::enable_recovery`].

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use gridcraft_model::Workbook;
use serde::{Deserialize, Serialize};

use crate::file_guard::{FileStamp, file_stamp};
use crate::io::FileKind;
use crate::{DocState, Session, Trust};

/// How often a changing workbook's copy is written.
const INTERVAL: Duration = Duration::from_secs(10);
/// How many workbooks are opened by themselves at start; the rest stay listed.
const REOPEN_MOST: usize = 10;
/// A copy older than this was seen and left: it is listed, not opened.
const RECENT: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// In a run's folder while its copies are being opened: when that run's work is found with it
/// again, opening it is what ended the last start, so it is only listed.
const OPENING: &str = "opening";
const LOCK: &str = "lock";

/// What a copy says about its workbook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub title: String,
    pub saved_at: SystemTime,
    /// The file the workbook came from or was last saved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// How that file looked when it was read or saved here, to tell whether it changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<FileStamp>,
    /// The copy is in the JSON format, not `.xlsx`.
    #[serde(default)]
    pub json: bool,
    /// The separator of the CSV file it came from, which `.xlsx` doesn't keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csv_delimiter: Option<u8>,
    /// Its content was written here, not opened from a file.
    #[serde(default)]
    pub local: bool,
}

/// A copy an earlier run left.
#[derive(Clone, Debug)]
pub struct Copy {
    /// Names the copy for `file.recover`.
    pub id: String,
    pub info: Info,
    dir: PathBuf,
}

impl Copy {
    fn info_file(&self) -> PathBuf {
        self.dir.join(format!("{}.info", stem(&self.id)))
    }
    fn data_file(&self) -> PathBuf {
        self.dir.join(format!("{}.copy", stem(&self.id)))
    }
    fn remove(&self) {
        // The description goes first: without it nothing lists the copy.
        let _ = fs::remove_file(self.info_file());
        let _ = fs::remove_file(self.data_file());
        remove_if_empty(&self.dir);
    }
}

/// A copy's file name without its run's folder.
fn stem(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

/// The work an open workbook was brought back from.
#[derive(Clone, Debug)]
pub struct Recovered {
    /// When the copy was written.
    pub saved_at: SystemTime,
    /// The old copy, kept until this run has written its own.
    from: Copy,
}

#[allow(clippy::large_enum_variant)] // one or two in the queue at a time
enum Job {
    Write { uid: u64, wb: Arc<Workbook>, info: Info, replaces: Option<Copy> },
    Remove { uid: u64 },
}

/// One open workbook's copy.
struct Slot {
    /// The workbook as last sent to the worker.
    wb: Arc<Workbook>,
    path: Option<String>,
    at: Instant,
}

pub struct Recovery {
    dir: PathBuf,
    /// Locked while this run lasts.
    lock: Option<File>,
    slots: HashMap<u64, Slot>,
    /// When a workbook was first seen changed, before its first copy.
    changed: HashMap<u64, Instant>,
    jobs: Option<Sender<Job>>,
    worker: Option<std::thread::JoinHandle<()>>,
    failures: Receiver<String>,
    /// What earlier runs left and nobody has opened or removed, newest first.
    left: Vec<Copy>,
    interval: Duration,
}

impl std::fmt::Debug for Recovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recovery").field("dir", &self.dir).field("left", &self.left).finish_non_exhaustive()
    }
}

/// Creates a folder only the person can look into.
fn private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes a file only the person can read, whole or not at all.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("part");
    let _ = fs::remove_file(&tmp);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = opts.open(&tmp).and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all())).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Removes a finished run's folder once it holds no copies.
fn remove_if_empty(dir: &Path) {
    let holds_copies = fs::read_dir(dir).is_ok_and(|list| list.flatten().any(|f| f.path().extension().is_some_and(|e| e == "info" || e == "copy")));
    if !holds_copies {
        let _ = fs::remove_file(dir.join(OPENING));
        let _ = fs::remove_file(dir.join(LOCK));
        let _ = fs::remove_dir(dir);
    }
}

/// The bytes Save would write of `wb`.
fn copy_bytes(wb: &Workbook, info: &Info) -> crate::Result<Vec<u8>> {
    let kind = if info.json { FileKind::Json } else { FileKind::Xlsx };
    crate::io::save_bytes_as(wb, &format!("{}.xlsx", info.title), kind)
}

fn write_copy(dir: &Path, uid: u64, wb: &Workbook, info: &Info) -> Result<(), String> {
    let data = copy_bytes(wb, info).map_err(|e| e.to_string())?;
    let said = serde_json::to_vec(info).map_err(|e| e.to_string())?;
    // The data first: a copy is listed by its description, which only ever names whole data.
    write_private(&dir.join(format!("{uid}.copy")), &data).map_err(|e| e.to_string())?;
    write_private(&dir.join(format!("{uid}.info")), &said).map_err(|e| e.to_string())
}

fn work(dir: &Path, jobs: &Receiver<Job>, failed: &Sender<String>) {
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Write { uid, wb, info, replaces } => {
                // Writing a workbook must not end the app, whatever is in it.
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| write_copy(dir, uid, &wb, &info)))
                    .unwrap_or_else(|_| Err("the workbook couldn't be written".into()));
                match done {
                    Ok(()) => {
                        if let Some(old) = replaces {
                            old.remove();
                        }
                    }
                    Err(e) => {
                        let _ = failed.send(e);
                    }
                }
            }
            Job::Remove { uid } => {
                let _ = fs::remove_file(dir.join(format!("{uid}.info")));
                let _ = fs::remove_file(dir.join(format!("{uid}.copy")));
            }
        }
    }
}

/// The copies runs that are over left under `root`, newest first.
fn left_behind(root: &Path) -> Vec<Copy> {
    let Ok(list) = fs::read_dir(root) else { return Vec::new() };
    let mut out = Vec::new();
    for dir in list.flatten().map(|d| d.path()).filter(|d| d.is_dir()) {
        // A run that is still going holds its lock.
        let Ok(lock) = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(LOCK)) else { continue };
        if lock.try_lock().is_err() {
            continue;
        }
        let run = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        for file in fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()) {
            if file.extension().is_none_or(|e| e != "info") {
                continue;
            }
            let info = fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Info>(&b).ok());
            let (Some(info), Some(name)) = (info, file.file_stem().and_then(|n| n.to_str())) else { continue };
            let copy = Copy { id: format!("{run}/{name}"), info, dir: dir.clone() };
            if copy.data_file().is_file() {
                out.push(copy);
            }
        }
        drop(lock);
        remove_if_empty(&dir);
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.info.saved_at));
    out
}

impl Recovery {
    fn start(root: &Path) -> io::Result<Recovery> {
        private_dir(root)?;
        let left = left_behind(root);
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = root.join(format!("{}-{stamp}", std::process::id()));
        private_dir(&dir)?;
        let lock = OpenOptions::new().read(true).write(true).create_new(true).open(dir.join(LOCK))?;
        lock.try_lock().map_err(|e| io::Error::other(e.to_string()))?;
        let (jobs, queue) = channel();
        let (failed, failures) = channel();
        let at = dir.clone();
        let worker = std::thread::Builder::new().name("recovery".into()).spawn(move || work(&at, &queue, &failed))?;
        Ok(Recovery {
            dir,
            lock: Some(lock),
            slots: HashMap::new(),
            changed: HashMap::new(),
            jobs: Some(jobs),
            worker: Some(worker),
            failures,
            left,
            interval: INTERVAL,
        })
    }

    fn send(&self, job: Job) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(job);
        }
    }

    /// Copies what has changed and removes the copies of what is saved or closed. `now` writes
    /// every changed workbook without waiting for its turn.
    fn sync(&mut self, docs: &mut [DocState], now: bool) {
        for e in self.failures.try_iter() {
            log::warn!("an unsaved workbook's copy was not written: {e}");
        }
        let gone: Vec<u64> = self.slots.keys().copied().filter(|uid| !docs.iter().any(|d| d.uid == *uid && d.is_dirty())).collect();
        for uid in gone {
            self.slots.remove(&uid);
            self.send(Job::Remove { uid });
        }
        self.changed.retain(|uid, _| docs.iter().any(|d| d.uid == *uid && d.is_dirty()));
        for d in docs.iter_mut() {
            if !d.is_dirty() {
                // Saved, or gone back to its file: the work it was brought back from is settled.
                if let Some(r) = d.recovered.take() {
                    r.from.remove();
                }
                continue;
            }
            // A workbook that came password-protected leaves no readable copy of itself behind.
            if d.was_encrypted {
                continue;
            }
            let due = match self.slots.get(&d.uid) {
                Some(slot) if Arc::ptr_eq(&slot.wb, &d.wb) && slot.path == d.path => false,
                Some(slot) => now || slot.at.elapsed() >= self.interval,
                None => now || self.changed.entry(d.uid).or_insert_with(Instant::now).elapsed() >= self.interval.min(Duration::from_secs(2)),
            };
            if !due {
                continue;
            }
            let info = Info {
                title: d.display_title(),
                saved_at: SystemTime::now(),
                path: d.path.clone(),
                stamp: d.disk,
                json: d.path.as_deref().and_then(FileKind::from_path) == Some(FileKind::Json),
                csv_delimiter: d.wb.csv_delimiter,
                local: d.trust == Trust::Local,
            };
            self.slots.insert(d.uid, Slot { wb: d.wb.clone(), path: d.path.clone(), at: Instant::now() });
            self.send(Job::Write { uid: d.uid, wb: d.wb.clone(), info, replaces: d.recovered.as_ref().map(|r| r.from.clone()) });
        }
    }

    /// Lets the worker finish what it was sent.
    fn finish(&mut self) {
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Recovery {
    /// Quitting leaves a copy only of workbooks still unsaved (the app is being ended, not closed).
    fn drop(&mut self) {
        self.finish();
        self.lock = None;
        remove_if_empty(&self.dir);
    }
}

impl DocState {
    /// The work kept after a crash that this workbook was opened from, until it is saved.
    pub fn recovered(&self) -> Option<&Recovered> {
        self.recovered.as_ref()
    }

    /// Makes the workbook count as unsaved, as when its file has gone.
    pub(crate) fn mark_unsaved(&mut self) {
        if !self.is_dirty() {
            self.saved = Arc::new((*self.wb).clone());
        }
    }
}

impl Session {
    /// Starts keeping copies of unsaved workbooks in `root`, a folder of the host's own.
    pub fn enable_recovery(&mut self, root: &Path) -> Result<(), String> {
        self.recovery = Some(Recovery::start(root).map_err(|e| format!("{}: {e}", root.display()))?);
        Ok(())
    }

    /// Opens again what the last run left unsaved, newest in front: how many workbooks. With
    /// `keep_front` the workbook in front now (one the person asked for) stays there.
    pub fn reopen_after_crash(&mut self, keep_front: bool) -> usize {
        let Some(r) = &self.recovery else { return 0 };
        let now = SystemTime::now();
        let copies: Vec<Copy> = r
            .left
            .iter()
            .filter(|c| !c.dir.join(OPENING).exists() && now.duration_since(c.info.saved_at).is_ok_and(|age| age < RECENT))
            .take(REOPEN_MOST)
            .cloned()
            .collect();
        if copies.is_empty() {
            return 0;
        }
        let dirs: std::collections::HashSet<PathBuf> = copies.iter().map(|c| c.dir.clone()).collect();
        for dir in &dirs {
            let _ = fs::write(dir.join(OPENING), b"");
        }
        let front = self.active_window().filter(|_| keep_front);
        let mut opened = 0;
        let mut newest = None;
        // Newest first: of two copies of one file, the newest is the one that keeps the file.
        for copy in &copies {
            match self.open_copy(&copy.id) {
                Ok(()) => {
                    opened += 1;
                    newest = newest.or(self.active_window());
                }
                Err(e) => log::warn!("unsaved work was not opened again: {e}"),
            }
        }
        if let Some(w) = front.or(newest) {
            self.activate_window(w);
        }
        for dir in &dirs {
            let _ = fs::remove_file(dir.join(OPENING));
        }
        opened
    }

    /// What earlier runs left unsaved that isn't open, newest first.
    pub fn recovery_copies(&self) -> &[Copy] {
        self.recovery.as_ref().map_or(&[], |r| &r.left)
    }

    /// Opens the copy called `id`, unsaved, knowing the file it came from.
    pub fn open_copy(&mut self, id: &str) -> Result<(), String> {
        let gone = || "That recovery copy is no longer there.".to_string();
        let copy = self.recovery.as_ref().and_then(|r| r.left.iter().find(|c| c.id == id)).cloned().ok_or_else(gone)?;
        let bytes = fs::read(copy.data_file()).map_err(|_| gone())?;
        let name = if copy.info.json { "copy.json" } else { "copy.xlsx" };
        let (mut wb, _) = crate::io::open_bytes(name, &bytes).map_err(|e| e.to_string())?;
        // Its file, unless that has gone or is open already: then Save asks where to put it.
        let path = copy.info.path.clone().filter(|p| {
            file_stamp(Path::new(p)).is_some() && !self.documents().iter().any(|d| d.path.as_deref() == Some(p.as_str()) && d.is_dirty())
        });
        // The same file open and untouched gives way to the work done on it.
        let clean = path.as_deref().and_then(|p| self.documents().iter().position(|d| d.path.as_deref() == Some(p)));
        wb.csv_delimiter = copy.info.csv_delimiter;
        wb.source_dir = copy.info.path.as_deref().and_then(crate::io::source_dir);
        wb.source_path = copy.info.path.as_deref().and_then(crate::io::source_path);
        let trust = if copy.info.local { Trust::Local } else { Trust::FromFile };
        let mut doc = DocState::new(wb, path, copy.info.title.clone(), trust);
        doc.disk = copy.info.stamp.filter(|_| doc.path.is_some());
        doc.recovered = Some(Recovered { saved_at: copy.info.saved_at, from: copy });
        doc.mark_unsaved();
        let blank = (self.documents().len() == 1 && self.active().is_some_and(DocState::is_untouched_blank)).then_some(0);
        if let Some(i) = clean.or(blank) {
            self.close_document(i);
        }
        self.add_document(doc);
        if let Some(r) = &mut self.recovery {
            r.left.retain(|c| c.id != id);
        }
        Ok(())
    }

    /// Deletes the copy called `id`.
    pub fn discard_copy(&mut self, id: &str) -> Result<(), String> {
        let r = self.recovery.as_mut().ok_or("no recovery copies are kept")?;
        let at = r.left.iter().position(|c| c.id == id).ok_or("That recovery copy is no longer there.")?;
        r.left.remove(at).remove();
        Ok(())
    }

    /// Called every frame by the desktop host: writes the copies that are due.
    pub fn recovery_tick(&mut self) {
        if let Some(mut r) = self.recovery.take() {
            r.sync(&mut self.docs, false);
            self.recovery = Some(r);
        }
    }

    /// How soon the host should call [`Session::recovery_tick`] again, while a change waits.
    pub fn recovery_wait(&self) -> Option<Duration> {
        let r = self.recovery.as_ref()?;
        let waits =
            |d: &DocState| d.is_dirty() && !d.was_encrypted && r.slots.get(&d.uid).is_none_or(|s| !Arc::ptr_eq(&s.wb, &d.wb) || s.path != d.path);
        self.docs.iter().any(waits).then_some(Duration::from_secs(1))
    }

    /// Quitting: removes the copies of what was saved or closed, and leaves those of anything
    /// still unsaved.
    pub fn end_recovery(&mut self) {
        self.recovery_tick();
        self.recovery = None;
    }

    /// Writes every unsaved workbook's copy now and waits for them (the system is ending the app).
    pub fn flush_recovery(&mut self) {
        if let Some(mut r) = self.recovery.take() {
            r.sync(&mut self.docs, true);
            r.finish();
            // `finish` ends the worker, so nothing more is written: the app is on its way out.
            self.recovery = Some(r);
        }
    }
}

#[cfg(test)]
mod tests;
