//! Holding on to the files open documents come from (desktop hosts only), so the file manager
//! can't delete or move a document while it is open, as Excel does, and noticing when it goes
//! anyway.
//!
//! - macOS: the file gets the user-immutable flag (Finder's Locked, `chflags uchg`), so Finder,
//!   and `rm` too, refuse to delete or rename it. Only a flag set here is ever cleared: a file
//!   that was locked already when it was opened is left alone, and counts as read-only.
//! - Windows: a handle is kept open without `FILE_SHARE_DELETE` or `FILE_SHARE_WRITE`, so
//!   Explorer can't delete, rename or overwrite it while it is open.
//! - Everywhere: an owner file is written beside the document, named and laid out as Excel's
//!   (`~$` + name; see [`owner_file_name`]), holding the user name from File › Options, so Excel
//!   and other copies of Sheets see who has it open. Opening a file another program's owner file
//!   says is in use asks first (`file.open`'s `inUse`).
//! - The file is looked at about once a second; one that disappears anyway (a network drive with
//!   no flags, `rm` as root) marks its document unsaved, and [`Session::file_missing`] says so.
//!   One another program has written (where no lock holds) is [`Session::file_changed`], and one
//!   that can't be written to is [`Session::file_protected`]; Save asks before it touches either.
//!
//! Saves let go of the file first (safe save replaces it with a temporary file, which a locked or
//! held file refuses) and take hold of the new file after. Every lock and owner file is noted in
//! a record in the host's folder; the record of a run that crashed is found at the next start and
//! what it left is undone.
//!
//! Nothing happens until the host calls [`Session::enable_file_protection`]: headless sessions,
//! the command line, agents' own sessions and tests leave files as they are.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::Session;

/// How often the open documents' files are looked at.
pub const POLL: Duration = Duration::from_secs(1);

/// The size of an owner file, as Excel writes it.
const OWNER_FILE_LEN: usize = 165;
/// Where its UTF-16 copy of the user name starts, with the length in two bytes.
const OWNER_WIDE: usize = 55;
/// Characters of the user name an owner file holds.
const OWNER_NAME_CHARS: usize = 54;

/// How a file looked when it was read or saved here: enough to tell that another program wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    /// When the file was last written, where the file system says.
    pub fn modified(&self) -> Option<std::time::SystemTime> {
        self.modified
    }
}

/// The [`FileStamp`] of the file at `path`, `None` when there is none (or it can't be looked at).
pub fn file_stamp(path: &Path) -> Option<FileStamp> {
    fs::metadata(path).ok().filter(fs::Metadata::is_file).map(|m| FileStamp { len: m.len(), modified: m.modified().ok() })
}

/// A path beside `path`, called `stem` with its extension, or `stem 2`, `stem 3`… when taken
/// (by anything, even a link that leads nowhere).
pub fn free_name(path: &Path, stem: &str) -> Option<PathBuf> {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..1000)
        .map(|n| path.with_file_name(if n == 1 { format!("{stem}{ext}") } else { format!("{stem} {n}{ext}") }))
        .find(|p| fs::symlink_metadata(p).is_err())
}

/// The name of the owner file Excel keeps beside a workbook called `name` while it is open: `~$`
/// before the whole name (`Budget.xlsx` → `~$Budget.xlsx`).
pub fn owner_file_name(name: &str) -> String {
    format!("~${name}")
}

/// Whether `name` is an owner file's name (Excel's or Word's, or ours): never a workbook to list.
pub fn is_owner_file_name(name: &str) -> bool {
    name.starts_with("~$")
}

/// The owner file of the document at `path`, `None` for a name that isn't valid Unicode.
pub fn owner_file_path(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    Some(path.with_file_name(owner_file_name(name)))
}

/// An owner file's bytes, laid out as Excel's: the name's length in one byte and the name in a
/// single-byte encoding (`?` for what it can't hold), padded with spaces; then, from byte 55,
/// the name's length in UTF-16 units in two bytes and the name in UTF-16, padded to 165 bytes.
pub fn owner_file_bytes(user: &str) -> Vec<u8> {
    // As many whole characters as both copies hold.
    let mut name: Vec<char> = Vec::new();
    let mut units: Vec<u16> = Vec::new();
    for c in user.trim().chars().filter(|c| !c.is_control()) {
        let mut buf = [0u16; 2];
        let more = c.encode_utf16(&mut buf);
        if name.len() >= OWNER_NAME_CHARS || units.len() + more.len() > (OWNER_FILE_LEN - OWNER_WIDE - 2) / 2 {
            break;
        }
        units.extend_from_slice(more);
        name.push(c);
    }
    let mut out = vec![b' '; OWNER_WIDE];
    out[0] = u8::try_from(name.len()).unwrap_or(u8::MAX);
    for (i, c) in name.iter().enumerate() {
        out[i + 1] = u8::try_from(u32::from(*c)).ok().filter(|b| *b >= 0x20).unwrap_or(b'?');
    }
    out.extend_from_slice(&u16::try_from(units.len()).unwrap_or(0).to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    while out.len() < OWNER_FILE_LEN {
        out.extend_from_slice(&[b' ', 0]);
    }
    out
}

/// The user name in an owner file's bytes (Excel's or ours), `None` when it names nobody.
pub fn owner_of_bytes(bytes: &[u8]) -> Option<String> {
    let clean = |s: String| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    if let (Some(lo), Some(hi)) = (bytes.get(OWNER_WIDE), bytes.get(OWNER_WIDE + 1)) {
        let n = usize::from(u16::from_le_bytes([*lo, *hi]));
        if (1..=OWNER_NAME_CHARS).contains(&n)
            && let Some(raw) = bytes.get(OWNER_WIDE + 2..OWNER_WIDE + 2 + 2 * n)
        {
            let units = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
            let name: String = char::decode_utf16(units).filter_map(Result::ok).collect();
            if let Some(name) = clean(name) {
                return Some(name);
            }
        }
    }
    let n = usize::from(*bytes.first()?);
    let raw = bytes.get(1..1 + n)?;
    clean(raw.iter().map(|b| char::from(*b)).collect())
}

/// Who another program's owner file beside `path` says has the document open: `Some("")` when
/// the file is there but names nobody, `None` when there is no owner file.
pub fn owner_of(path: &Path) -> Option<String> {
    let owner = owner_file_path(path)?;
    let meta = fs::symlink_metadata(&owner).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let _ = File::open(&owner).and_then(|f| f.take(4096).read_to_end(&mut bytes));
    Some(owner_of_bytes(&bytes).unwrap_or_default())
}

/// How `file.open` was told to open a file another program's owner file says is in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// Open read-only: nothing is held, and Save asks for another file.
    ReadOnly,
    /// Open anyway: the other program's owner file stays, and the file isn't locked or held,
    /// so that program can still save it.
    Anyway,
}

/// One open document's file and what is held of it.
#[derive(Debug)]
struct Entry {
    path: PathBuf,
    read_only: bool,
    /// Opened beside another program that has it open: nothing is locked or held.
    shared: bool,
    /// The immutable flag was set here, and is cleared on letting go.
    locked: bool,
    /// The owner file written here.
    owner: Option<PathBuf>,
    #[cfg(windows)]
    handle: Option<File>,
    /// Let go of for a save; taken again by the next sync.
    suspended: bool,
    /// The file was there once (a document named after a file that isn't there is not watched).
    watched: bool,
    /// The file has gone since.
    missing: bool,
    /// The file itself can't be written to (its permissions, or a lock the person set).
    protected: bool,
    /// Another program wrote the file since it was read or saved here.
    changed: bool,
}

/// What one run of the app holds, as its record lists it.
#[derive(Default, Serialize, Deserialize)]
struct Record {
    files: Vec<RecordEntry>,
}

#[derive(Serialize, Deserialize)]
struct RecordEntry {
    path: PathBuf,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    owner: Option<PathBuf>,
}

/// The files this session's open documents come from, and what is held of them.
pub struct FileGuards {
    /// This run's record, kept locked while the run lasts so a later start can tell it from a
    /// crashed run's.
    record: Option<(PathBuf, File)>,
    entries: HashMap<u64, Entry>,
    /// How a file being opened now is to be held, until the next sync takes it up.
    pending: Vec<(PathBuf, Opening)>,
    last_poll: Option<Instant>,
}

impl std::fmt::Debug for FileGuards {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileGuards").field("entries", &self.entries).finish_non_exhaustive()
    }
}

impl FileGuards {
    /// Starts keeping records in `dir`, first undoing what crashed runs' records list.
    pub fn start(dir: &Path) -> io::Result<FileGuards> {
        fs::create_dir_all(dir)?;
        clean_up_after_crashes(dir);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = dir.join(format!("{}-{stamp}.json", std::process::id()));
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(&path)?;
        file.try_lock().map_err(|e| io::Error::other(e.to_string()))?;
        let mut guards = FileGuards { record: Some((path, file)), entries: HashMap::new(), pending: Vec::new(), last_poll: None };
        guards.write_record();
        Ok(guards)
    }

    /// Lets go of the files whose documents have closed or moved to another file and takes hold
    /// of the ones newly open, and of the ones let go of for a save. `docs` is every open
    /// document's id and file.
    fn sync(&mut self, docs: &[(u64, Option<PathBuf>)], user: &str) {
        let mut changed = false;
        let gone: Vec<u64> = self
            .entries
            .iter()
            .filter(|(id, e)| !docs.iter().any(|(d, p)| d == *id && p.as_deref() == Some(e.path.as_path())))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some(mut e) = self.entries.remove(&id) {
                release(&mut e);
                changed = true;
            }
        }
        for (id, path) in docs {
            let Some(path) = path else { continue };
            match self.entries.get_mut(id) {
                Some(e) if e.suspended => {
                    resume(e);
                    changed = true;
                    // The save may only have asked: the next tick looks at the file straight away.
                    self.last_poll = None;
                }
                Some(_) => {}
                None => {
                    let opening = self.pending.iter().find(|(p, _)| p == path).map(|(_, o)| *o);
                    self.entries.insert(*id, acquire(path, user, opening));
                    changed = true;
                }
            }
        }
        self.pending.clear();
        if changed {
            self.write_record();
        }
    }

    /// Lets go of the files at `paths` for a save; the next sync takes them again.
    fn suspend(&mut self, paths: &[PathBuf]) {
        let mut changed = false;
        for e in self.entries.values_mut().filter(|e| paths.contains(&e.path)) {
            suspend(e);
            changed = true;
        }
        if changed {
            self.write_record();
        }
    }

    /// Looks at each watched file: the ids of the documents whose file has just gone. `stamps`
    /// is how each open document's file looked when it was read or saved here.
    fn poll(&mut self, stamps: &[(u64, Option<FileStamp>)]) -> Vec<u64> {
        let mut gone = Vec::new();
        let mut changed = false;
        for (id, e) in &mut self.entries {
            if e.read_only || e.suspended || !e.watched {
                continue;
            }
            let there = fs::metadata(&e.path).is_ok_and(|m| m.is_file());
            if there {
                e.protected = is_protected(e);
                let stamp = stamps.iter().find(|(d, _)| d == id).and_then(|(_, stamp)| *stamp);
                e.changed = stamp.is_some() && file_stamp(&e.path) != stamp;
            } else {
                (e.protected, e.changed) = (false, false);
            }
            if !there && !e.missing {
                e.missing = true;
                // Nothing is locked or held any more: the file it was is gone.
                #[cfg(windows)]
                {
                    e.handle = None;
                }
                e.locked = false;
                gone.push(*id);
                changed = true;
            } else if there && e.missing {
                // Put back (from the Bin, say): hold it again.
                e.missing = false;
                hold(e);
                changed = true;
            }
        }
        if changed {
            self.write_record();
        }
        gone
    }

    /// Writes what is held now to this run's record.
    fn write_record(&mut self) {
        let Some((path, file)) = &mut self.record else { return };
        let record = Record {
            files: self
                .entries
                .values()
                .filter(|e| e.locked || e.owner.is_some())
                .map(|e| RecordEntry { path: e.path.clone(), locked: e.locked, owner: e.owner.clone() })
                .collect(),
        };
        let bytes = serde_json::to_vec(&record).unwrap_or_default();
        let written = file.set_len(0).and_then(|()| file.rewind()).and_then(|()| file.write_all(&bytes)).and_then(|()| file.flush());
        if let Err(e) = written {
            log::warn!("open-file record {}: {e}", path.display());
        }
    }
}

impl Drop for FileGuards {
    /// Quitting (or turning protection off) lets go of every file and removes the record.
    fn drop(&mut self) {
        for e in self.entries.values_mut() {
            release(e);
        }
        self.entries.clear();
        if let Some((path, file)) = self.record.take() {
            drop(file);
            let _ = fs::remove_file(path);
        }
    }
}

/// Undoes what the records of runs that ended without letting go list: the flags they set and
/// the owner files they wrote. A record still locked belongs to a running copy and is left.
fn clean_up_after_crashes(dir: &Path) {
    let Ok(list) = fs::read_dir(dir) else { return };
    for item in list.flatten() {
        let path = item.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(mut file) = OpenOptions::new().read(true).write(true).open(&path) else { continue };
        if file.try_lock().is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        let _ = file.read_to_end(&mut bytes);
        let record: Record = serde_json::from_slice(&bytes).unwrap_or_default();
        for entry in record.files {
            if entry.locked {
                log::info!("clearing the lock a previous run left on {}", entry.path.display());
                let _ = os::set_locked(&entry.path, false);
            }
            if let Some(owner) = entry.owner {
                let _ = fs::remove_file(owner);
            }
        }
        drop(file);
        let _ = fs::remove_file(&path);
    }
}

/// Takes hold of a newly open document's file.
fn acquire(path: &Path, user: &str, opening: Option<Opening>) -> Entry {
    let mut e = Entry {
        path: path.to_path_buf(),
        read_only: opening == Some(Opening::ReadOnly),
        shared: opening == Some(Opening::Anyway),
        locked: false,
        owner: None,
        #[cfg(windows)]
        handle: None,
        suspended: false,
        watched: fs::metadata(path).is_ok_and(|m| m.is_file()),
        missing: false,
        protected: false,
        changed: false,
    };
    e.protected = e.watched && is_protected(&e);
    if e.read_only || !e.watched {
        return e;
    }
    if !e.shared {
        e.owner = write_owner_file(path, user);
    }
    hold(&mut e);
    e
}

/// Whether the file refuses writing for a reason of its own, not the lock set here.
fn is_protected(e: &Entry) -> bool {
    if e.locked { fs::metadata(&e.path).is_ok_and(|m| m.permissions().readonly()) } else { !can_write(&e.path) }
}

/// Whether the file at `path` may be written to: false when its permissions or a lock (Finder's
/// Locked) refuse it. A safe save puts a new file in place of the old one, which such a file
/// doesn't stop, so a save has to look. A file that isn't there refuses nothing.
pub fn can_write(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() => !meta.permissions().readonly() && os::allows_writing(path),
        _ => true,
    }
}

/// Writes the owner file beside `path`, unless there is one already. A folder that refuses it
/// (read-only, say) just has none.
fn write_owner_file(path: &Path, user: &str) -> Option<PathBuf> {
    let owner = owner_file_path(path)?;
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_ATTRIBUTE_HIDDEN, as Excel's.
        opts.attributes(0x2);
    }
    let mut file = opts.open(&owner).ok()?;
    if file.write_all(&owner_file_bytes(user)).is_err() {
        drop(file);
        let _ = fs::remove_file(&owner);
        return None;
    }
    drop(file);
    os::hide(&owner);
    Some(owner)
}

/// Locks (macOS) or holds (Windows) the file, unless it is shared with another program or the
/// person locked it themselves.
fn hold(e: &mut Entry) {
    if e.read_only || e.shared || e.missing {
        return;
    }
    if !e.locked && !os::is_locked(&e.path) && os::set_locked(&e.path, true).is_ok() {
        e.locked = os::LOCKS;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        if e.handle.is_none() {
            // FILE_SHARE_READ only: others may read it, not write, rename or delete it.
            e.handle = OpenOptions::new().read(true).share_mode(0x1).open(&e.path).ok();
        }
    }
}

/// Lets go of the file for a save; the owner file stays.
fn suspend(e: &mut Entry) {
    if e.locked && os::set_locked(&e.path, false).is_ok() {
        e.locked = false;
    }
    // A file that went away is no longer locked by anyone.
    if e.locked && fs::metadata(&e.path).is_err() {
        e.locked = false;
    }
    #[cfg(windows)]
    {
        e.handle = None;
    }
    e.suspended = true;
}

/// Takes hold again after a save: of the file the save left, now there again if it had gone.
fn resume(e: &mut Entry) {
    e.suspended = false;
    e.changed = false;
    if fs::metadata(&e.path).is_ok_and(|m| m.is_file()) {
        e.watched = true;
        e.missing = false;
        e.protected = is_protected(e);
        hold(e);
    }
}

/// Lets go of the file for good: unlocks it and removes the owner file written here.
fn release(e: &mut Entry) {
    suspend(e);
    if let Some(owner) = e.owner.take() {
        let _ = fs::remove_file(owner);
    }
}

#[cfg(target_os = "macos")]
mod os {
    use nix::sys::stat::FileFlag;
    use std::io;
    use std::os::macos::fs::MetadataExt;
    use std::path::Path;

    /// Setting the flag locks the file here.
    pub(super) const LOCKS: bool = true;

    fn flags(path: &Path) -> io::Result<u32> {
        Ok(std::fs::metadata(path)?.st_flags())
    }

    fn set_flag(path: &Path, flag: FileFlag, on: bool) -> io::Result<()> {
        let now = flags(path)?;
        let bit = flag.bits();
        let new = if on { now | bit } else { now & !bit };
        if new == now {
            return Ok(());
        }
        nix::unistd::chflags(path, FileFlag::from_bits_retain(new)).map_err(io::Error::from)
    }

    /// Whether the file has the user-immutable flag (Finder's Locked).
    pub(super) fn is_locked(path: &Path) -> bool {
        flags(path).is_ok_and(|f| f & FileFlag::UF_IMMUTABLE.bits() != 0)
    }

    pub(super) fn set_locked(path: &Path, on: bool) -> io::Result<()> {
        set_flag(path, FileFlag::UF_IMMUTABLE, on)
    }

    /// Whether the system lets this person write to the file (its owner, access list and lock).
    /// Anything but a plain refusal counts as yes: the save itself then says what is wrong.
    pub(super) fn allows_writing(path: &Path) -> bool {
        use nix::errno::Errno;
        !matches!(nix::unistd::access(path, nix::unistd::AccessFlags::W_OK), Err(Errno::EACCES | Errno::EPERM | Errno::EROFS))
    }

    /// Hides the owner file in Finder, as Excel's is.
    pub(super) fn hide(path: &Path) {
        let _ = set_flag(path, FileFlag::UF_HIDDEN, true);
    }
}

#[cfg(not(target_os = "macos"))]
mod os {
    use std::io;
    use std::path::Path;

    /// No flag locks a file here (Windows holds a handle instead).
    pub(super) const LOCKS: bool = false;

    pub(super) fn is_locked(_path: &Path) -> bool {
        false
    }

    pub(super) fn set_locked(_path: &Path, _on: bool) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// The permission bits, which [`super::can_write`] reads, are all that is looked at here.
    pub(super) fn allows_writing(_path: &Path) -> bool {
        true
    }

    /// Windows hides the owner file as it is made; elsewhere its `~$` name is all there is.
    pub(super) fn hide(_path: &Path) {}
}

impl Session {
    /// Holds on to the files open workbooks come from (see the module documentation), keeping
    /// the record of what is held in `dir`, a folder of the host's own. Undoes first what a run
    /// that crashed left. Desktop hosts call it once at start.
    pub fn enable_file_protection(&mut self, dir: &Path) -> Result<(), String> {
        self.file_guards = None;
        self.file_guards = Some(FileGuards::start(dir).map_err(|e| format!("{}: {e}", dir.display()))?);
        self.sync_file_guards();
        Ok(())
    }

    /// Lets go of every open workbook's file (quitting).
    pub fn release_file_guards(&mut self) {
        self.file_guards = None;
    }

    /// Whether files are held at all.
    pub fn file_protection_enabled(&self) -> bool {
        self.file_guards.is_some()
    }

    /// Writes `bytes` to `path` as [`crate::io::write_file`] does, first letting go of the file
    /// when an open workbook holds it (an export over one, or its own save). The file is taken
    /// hold of again by the next [`Session::sync_file_guards`], once a save has settled its path.
    pub(crate) fn write_file(&mut self, path: &str, bytes: &[u8]) -> crate::Result<()> {
        if let Some(g) = &mut self.file_guards {
            g.suspend(&[PathBuf::from(path)]);
        }
        let written = crate::io::write_file(path, bytes);
        if written.is_err() {
            self.sync_file_guards();
        }
        written
    }

    /// Brings what is held in line with the open workbooks' files.
    pub(crate) fn sync_file_guards(&mut self) {
        let Some(mut g) = self.file_guards.take() else { return };
        let docs: Vec<(u64, Option<PathBuf>)> = self.documents().iter().map(|d| (d.uid, d.path.as_deref().map(PathBuf::from))).collect();
        g.sync(&docs, &self.prefs.user_name);
        self.file_guards = Some(g);
    }

    /// Notes how the file at `path`, being opened now, is to be held.
    pub(crate) fn note_opening(&mut self, path: &Path, opening: Opening) {
        if let Some(g) = &mut self.file_guards {
            g.pending.push((path.to_path_buf(), opening));
        }
    }

    /// Called every frame by the desktop host: follows workbooks opened, closed or saved
    /// elsewhere and, once a [`POLL`], looks at each file. A workbook whose file has gone is
    /// marked unsaved, so closing or quitting asks about it.
    pub fn file_guard_tick(&mut self) {
        if self.file_guards.is_none() {
            return;
        }
        self.sync_file_guards();
        let now = Instant::now();
        let stamps: Vec<(u64, Option<FileStamp>)> = self.documents().iter().map(|d| (d.uid, d.disk)).collect();
        let Some(g) = &mut self.file_guards else { return };
        if g.last_poll.is_some_and(|t| now.duration_since(t) < POLL) {
            return;
        }
        g.last_poll = Some(now);
        for id in g.poll(&stamps) {
            if let Some(d) = self.document_index(id).and_then(|i| self.docs.get_mut(i)) {
                d.mark_unsaved();
            }
        }
    }

    /// How soon the host should call [`Session::file_guard_tick`] again, while any file is watched.
    pub fn file_guard_wait(&self) -> Option<Duration> {
        self.file_guards.as_ref().filter(|g| g.entries.values().any(|e| e.watched && !e.read_only)).map(|_| POLL)
    }

    /// Whether the active workbook's file was deleted or moved while it was open.
    pub fn file_missing(&self) -> bool {
        self.guard_entry().is_some_and(|e| e.missing)
    }

    /// Whether the active workbook was opened read-only: Save writes to another file.
    pub fn file_read_only(&self) -> bool {
        self.active().is_some_and(|d| d.read_only_source.is_some())
    }

    /// Whether the active workbook's file can't be written to: its permissions, or a lock the
    /// person set. Save asks for another file.
    pub fn file_protected(&self) -> bool {
        self.guard_entry().is_some_and(|e| e.protected)
    }

    /// Whether another program wrote the active workbook's file since it was read or saved here.
    pub fn file_changed(&self) -> bool {
        self.guard_entry().is_some_and(|e| e.changed)
    }

    /// When the active workbook's file was last written, by its own record.
    pub fn file_modified(&self) -> Option<std::time::SystemTime> {
        self.active()?.path.as_deref().and_then(|p| file_stamp(Path::new(p))).and_then(|stamp| stamp.modified())
    }

    /// Who another program's owner file beside `path` says has it open (see [`owner_of`]); an
    /// owner file this session wrote is its own, not another program's.
    pub fn foreign_owner(&self, path: &Path) -> Option<String> {
        let owner = owner_file_path(path)?;
        let ours = self.file_guards.as_ref().is_some_and(|g| g.entries.values().any(|e| e.owner.as_ref() == Some(&owner)));
        if ours { None } else { owner_of(path) }
    }

    /// Whether the file at `path`, the active workbook's own, may be written over without asking:
    /// `None` when it may, else what to ask (`fileChanged` or `fileProtected`). Looks at the file
    /// now, not as the last poll saw it.
    pub(crate) fn save_question(&self, path: &str) -> Option<&'static str> {
        self.file_guards.as_ref()?;
        let d = self.active().filter(|d| d.path.as_deref() == Some(path))?;
        let file = Path::new(path);
        let now = file_stamp(file)?;
        let held = self.guard_entry().is_some_and(|e| e.locked);
        if d.disk.is_some_and(|stamp| stamp != now) {
            Some("fileChanged")
        } else if if held { fs::metadata(file).is_ok_and(|m| m.permissions().readonly()) } else { !can_write(file) } {
            Some("fileProtected")
        } else {
            None
        }
    }

    /// Whether the workbook `uid` has had its file changed by another program, and whether that
    /// file can't be written to: for the titles of windows that aren't in front.
    pub fn file_notes(&self, uid: u64) -> (bool, bool) {
        self.guard_entry_of(uid).map_or((false, false), |e| (e.changed, e.protected))
    }

    fn guard_entry(&self) -> Option<&Entry> {
        self.guard_entry_of(self.active()?.uid)
    }

    fn guard_entry_of(&self, uid: u64) -> Option<&Entry> {
        let d = self.documents().iter().find(|d| d.uid == uid)?;
        let e = self.file_guards.as_ref()?.entries.get(&d.uid)?;
        (d.path.as_deref().map(Path::new) == Some(e.path.as_path())).then_some(e)
    }
}

#[cfg(test)]
mod tests;
