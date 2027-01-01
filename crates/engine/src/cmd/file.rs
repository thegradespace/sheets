//! File menu: new, open, save, close, export, properties, options.

use serde_json::{Value as Json, json};

use super::{CommandSpec, Result, Session, always, bad, bool_param, cmd, edit, has_doc, ok, str_param, target_sheet, u32_param};
use crate::{DocState, EngineError};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(noundo "file.new", "New Workbook", ["File"], Some("Cmd+N"), "{sample?: \"budget\"|\"sales\"|\"grades\"}", always, new_workbook),
        cmd!(noundo "file.open", "Open…", ["File"], Some("Cmd+O"), "{path} | {name, base64}, plus {password} for a password-protected workbook, {modifyPassword} for one with a password to modify (or {readOnly: true} to open it without; Save then asks for a new file; readOnly also opens a workbook another program has open, and {inUse: \"anyway\"} opens that one for editing), and {csvAsText?: bool} to keep every csv/tsv/txt field as text, with no number or date conversion (xlsx, xlsm, xls import, xlsb and ods data import, csv, tsv, txt, json)", always, open),
        cmd!(noundo "file.save", "Save", ["File"], Some("Cmd+S"), "{path?} (xlsx by default; .csv/.tsv/.json/.html/.pdf by extension)", has_doc, save),
        cmd!(noundo "file.settleChange", "Settle a Changed File", [], None, "{keep: \"mine\"|\"theirs\"|\"both\"}: when another program saved the workbook's file while it was open here, replaces the file with this workbook, opens the file as it is now (unsaved changes stay open as a workbook of their own), or saves this workbook beside it under a free name", has_doc, settle_change),
        cmd!(noundo "file.recover", "Recover Unsaved Work", [], None, "{id} | {id, discard: true} | {goBack: true}: opens or deletes a copy a crash left (see file.recoveryCopies), or puts back the saved file in place of the work kept after a crash", always, recover),
        cmd!(query "file.recoveryCopies", "Recovery Copies", [], None, "{} → [{id, title, savedAt (seconds since 1970), path}] newest first", always, recovery_copies),
        cmd!(noundo "file.saveAs", "Save As…", ["File"], Some("Cmd+Shift+S"), "{path} (.xlsx, .csv, .tsv, .json, .html, or .pdf: a PDF of the active sheet)", has_doc, save_as),
        cmd!(query "file.saveBytes", "Encode Workbook", [], None, "{format?: xlsx|csv|tsv|json|html} → {base64}", has_doc, save_bytes),
        cmd!(noundo "file.close", "Close", ["File"], Some("Cmd+W"), "{force?: bool, document?: bool} (closes the active window, or with `document` the workbook and all its windows; the workbook closes with its last window)", has_doc, close),
        cmd!(noundo "file.exportCsv", "Export as CSV", ["File", "Export"], None, "{path, sheet?, values?: bool} → {path, bytes}: writes the cells as displayed, like Excel's Save As CSV; `values: true` writes raw values instead (full-precision numbers, ISO 8601 dates and times, TRUE/FALSE)", has_doc, |s, p| export(s, p, "csv")),
        cmd!(noundo "file.exportHtml", "Save as Web Page", ["File", "Export"], None, "{path}", has_doc, |s, p| export(s, p, "html")),
        cmd!("file.properties", "Properties", ["File"], None, "{title?, subject?, author?, company?, keywords?, description?}", has_doc, properties),
        cmd!(
            query "file.options",
            "Options",
            ["File"],
            None,
            "{} → {calculation: {mode, iterative, maxIterations, maxChange, precisionAsDisplayed}} for the active workbook (the interface opens File › Options; change settings with their own commands, e.g. formulas.calculationOptions, view.theme, app.language.set)",
            always,
            options
        ),
        cmd!(noundo "window.activate", "Switch Window", ["Window"], None, "{window} | {doc} | {index} (a window id, a workbook id, or the workbook's position in the list)", has_doc, activate_window),
        cmd!(noundo "window.close", "Close Window", ["Window"], None, "{window?, doc?, force?: bool} → {closed, document}: closes a window (the active one by default); its workbook closes with its last window, asking first when it has unsaved changes unless `force`", has_doc, close_window),
        cmd!(query "window.list", "Windows", ["Window"], None, "{} → [{window, doc, index, title, dirty, active, hidden}]", always, |s, _| Ok(s.window_list())),
    ]
}

fn new_workbook(s: &mut Session, p: &Json) -> Result<Json> {
    let i = match str_param(p, "sample") {
        Some(name) => {
            let wb = crate::sample::build(name).ok_or_else(|| bad("file.new", format!("unknown sample `{name}`")))?;
            let title = crate::sample::title(name);
            s.add_document(DocState::new(wb, None, title, crate::Trust::Local))
        }
        None => s.new_workbook(),
    };
    Ok(json!({"index": i, "title": s.doc()?.display_title()}))
}

fn open(s: &mut Session, p: &Json) -> Result<Json> {
    // Another file is not in the region of the workbook in front.
    gridcraft_core::region::with(gridcraft_core::region::default_region(), || open_file(s, p))
}

fn open_file(s: &mut Session, p: &Json) -> Result<Json> {
    // Looked at before the file is read, so a write in between shows as a change.
    #[cfg(not(target_arch = "wasm32"))]
    let disk = str_param(p, "path").and_then(|path| crate::file_guard::file_stamp(std::path::Path::new(path)));
    let (name, bytes) = if let Some(b) = str_param(p, "base64") {
        (str_param(p, "name").unwrap_or("Book.xlsx").to_string(), crate::io::base64_decode(b).ok_or_else(|| bad("file.open", "invalid base64"))?)
    } else if let Some(path) = str_param(p, "path") {
        // Already open? Switch to it.
        if let Some(i) = s.documents().iter().position(|d| d.path.as_deref() == Some(path)) {
            s.set_active(i);
            return Ok(json!({"index": i, "alreadyOpen": true}));
        }
        if let Some(asked) = in_use(s, path, p)? {
            return Ok(asked);
        }
        (path.to_string(), crate::io::read_file(path)?)
    } else {
        s.ui_requests.push(crate::UiRequest::Dialog("open".into(), json!({})));
        return ok();
    };
    let encrypted = gridcraft_xlsx::sniff(&bytes) == gridcraft_xlsx::Format::Encrypted;
    let (mut wb, warnings) = crate::io::open_bytes_with(&name, &bytes, str_param(p, "password"), bool_param(p, "csvAsText").unwrap_or(false))?;
    // A password to modify: the right one or a read-only open, or the workbook doesn't open.
    let mut read_only = str_param(p, "path").is_some() && bool_param(p, "readOnly").unwrap_or(false);
    if let Some(hash) = wb.write_reservation.as_ref().and_then(|r| r.password.as_ref()) {
        read_only = bool_param(p, "readOnly").unwrap_or(false);
        match str_param(p, "modifyPassword") {
            _ if read_only => {}
            None => return Err(EngineError::Other(format!("'{name}' {}", crate::io::MODIFY_PASSWORD_REQUIRED))),
            Some(pw) if !hash.verify(pw).map_err(|e| bad("file.open", e))? => {
                return Err(EngineError::Other(crate::io::WRONG_PASSWORD.into()));
            }
            Some(_) => {}
        }
    }
    wb.source_dir = str_param(p, "path").and_then(crate::io::source_dir);
    // What `CELL("filename")` reports (#1489). A workbook opened from bytes knows its name but
    // never a folder, so it reports `[name]Sheet` with none; an import reports the file it came
    // from, as Excel does, even though Save must still ask where to put the .xlsx.
    wb.source_path = match str_param(p, "path") {
        Some(path) => crate::io::source_path(path),
        None => Some(std::path::PathBuf::from(&name)),
    };
    // A web page is an import too: saved back as a page it would keep one sheet's values, not the
    // sheets its tables opened as.
    let imported =
        matches!(
            crate::io::FileKind::from_path(&name),
            Some(crate::io::FileKind::Ods | crate::io::FileKind::Xlsb | crate::io::FileKind::Xls | crate::io::FileKind::Html)
        ) || matches!(gridcraft_xlsx::sniff(&bytes), gridcraft_xlsx::Format::Ods | gridcraft_xlsx::Format::Xlsb | gridcraft_xlsx::Format::Xls);
    let title = if imported {
        format!("{} (imported).xlsx", std::path::Path::new(&name).file_stem().and_then(std::ffi::OsStr::to_str).unwrap_or("Book"))
    } else {
        std::path::Path::new(&name).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or("Book").to_string()
    };
    // An import has no save target: ordinary Save must ask for a new destination. Neither does a
    // workbook decrypted with its password, so Save never replaces the encrypted original with
    // an unprotected copy.
    let path = str_param(p, "path").filter(|_| !imported && !encrypted && !read_only).map(str::to_string);
    let content_kind = (crate::io::FileKind::from_path(&name).is_none() && gridcraft_xlsx::sniff(&bytes) == gridcraft_xlsx::Format::Xlsx)
        .then_some(crate::io::FileKind::Xlsx);
    let csv = super::region::opened(&mut wb, &name, bytes);
    // Replace an untouched blank Book1 like Excel does.
    if s.documents().len() == 1 && s.active().is_some_and(DocState::is_untouched_blank) {
        s.close_document(0);
    }
    // Someone else may have made the file: its active content asks before it runs.
    let mut doc = DocState::new(wb, path, title, crate::Trust::FromFile);
    #[cfg(not(target_arch = "wasm32"))]
    {
        doc.disk = disk.filter(|_| doc.path.is_some());
    }
    doc.was_encrypted = encrypted;
    if read_only {
        doc.read_only_source = str_param(p, "path").map(str::to_string);
    }
    doc.content_kind = content_kind;
    doc.csv = csv;
    let i = s.add_document(doc);
    let waiting = s.book_links().iter().any(|b| !b.open);
    s.doc_mut()?.links_waiting = waiting;
    // Dates and money show as they are, not as ####, when the bar speaks of them. The file has no
    // widths to keep, and opening it changes nothing in it.
    if s.active().is_some_and(|d| d.csv.is_some())
        && let Some(used) = s.active().and_then(|d| d.wb.sheet(0)).and_then(gridcraft_model::Sheet::used_range)
    {
        super::format::widen_for_numbers(s, &json!({"range": used.a1()}))?;
        let d = s.doc_mut()?;
        d.saved = d.wb.clone();
    }
    // The decrypted-workbook notice is for the info bar, not a message box.
    let shown: Vec<&str> = warnings.iter().map(String::as_str).filter(|w| *w != crate::io::DECRYPTED_NOTICE).collect();
    if !shown.is_empty() {
        let mut message = shown.iter().take(5).copied().collect::<Vec<_>>().join("\n\n");
        if shown.len() > 5 {
            message.push_str(&format!("\n\n{} additional import warnings.", shown.len() - 5));
        }
        s.ui_requests.push(crate::UiRequest::Message(message));
    }
    let d = s.doc()?;
    Ok(
        json!({"index": i, "title": d.display_title(), "sheets": d.wb.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>(), "warnings": warnings}),
    )
}

/// Whether two paths name one file, whatever their spelling (`./book.xlsx`, a symlink).
fn same_file(a: &str, b: &str) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn save(s: &mut Session, p: &Json) -> Result<Json> {
    let path = match str_param(p, "path").map(str::to_string).or_else(|| s.active().and_then(|d| d.path.clone())) {
        Some(p) => p,
        None => {
            s.ui_requests.push(crate::UiRequest::Dialog("saveAs".into(), json!({})));
            return ok();
        }
    };
    if s.active().and_then(|d| d.read_only_source.as_deref()).is_some_and(|src| same_file(src, &path)) {
        return Err(bad("file.save", "is open read-only here. Save As to another file."));
    }
    // A PDF is a print of the sheet (Page Setup applies), not a copy of the workbook: the
    // document keeps its file and its unsaved changes.
    if std::path::Path::new(&path).extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return super::print::export_pdf(s, &json!({"path": path}));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if !bool_param(p, "overwrite").unwrap_or(false)
        && let Some(question) = s.save_question(&path)
    {
        s.ui_requests.push(crate::UiRequest::Dialog(question.into(), json!({})));
        return Ok(json!({"saved": false, "asked": question}));
    }
    let d = s.doc()?;
    // The document's own file keeps the format its content had when opened; any other path
    // goes by its extension. Relative paths to linked workbooks are rewritten for the new folder.
    let kind = crate::io::FileKind::from_path(&path).or(d.content_kind.filter(|_| d.path.as_deref() == Some(path.as_str())));
    let rebased = crate::io::source_dir(&path).and_then(|f| gridcraft_xlsx::rebase_links(&d.wb, &f));
    let wb = rebased.as_ref().unwrap_or(&d.wb);
    let bytes = match kind {
        Some(kind) => crate::io::save_bytes_as(wb, &path, kind)?,
        None => crate::io::save_bytes(wb, &path)?,
    };
    let distinct = distinct_count_fields(wb);
    s.write_file(&path, &bytes)?;
    // Only a field the user was not told about yet raises the notice: a known path is no proof,
    // since a Distinct Count added after an earlier save is still unreported.
    let d = s.doc_mut()?;
    d.csv = None;
    let distinct_notice = kind == Some(crate::io::FileKind::Xlsx) && distinct.iter().any(|f| !d.distinct_disclosed.contains(f));
    if kind == Some(crate::io::FileKind::Xlsx) {
        d.distinct_disclosed = distinct;
    }
    // A full format becomes the document's file and saves it. So does a CSV for a workbook that is
    // one (or has no file yet), and a bar says what it leaves out; for another it is a copy.
    let text = d.takes_text_file(kind);
    if text || matches!(kind, Some(crate::io::FileKind::Xlsx | crate::io::FileKind::Json)) {
        // The new file is the workbook's own now, so `CELL("filename")` reports it (#1489). Set
        // before the `saved` snapshot, or the workbook would read as dirty the moment it was
        // saved; and only when it changes, so an ordinary Save does not clone the workbook.
        let file = crate::io::source_path(&path);
        if d.wb.source_path != file {
            std::sync::Arc::make_mut(&mut d.wb).source_path = file;
        }
        d.saved = d.wb.clone();
        d.path = Some(path.clone());
        d.read_only_source = None;
        d.was_encrypted = false;
        if text {
            d.note_left_out();
        } else {
            d.left_out_read();
            d.left_out_told.clear();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if d.path.as_deref() == Some(path.as_str()) {
            d.disk = crate::file_guard::file_stamp(std::path::Path::new(&path));
        }
        s.sync_file_guards();
    }
    if distinct_notice {
        s.ui_requests.push(crate::UiRequest::Message(DISTINCT_COUNT_NOTICE.into()));
    }
    Ok(json!({"path": path, "bytes": bytes.len()}))
}

/// Asks before opening a workbook another program's owner file says is open (only while the
/// desktop app holds files): the result to give when it asked.
#[cfg(not(target_arch = "wasm32"))]
fn in_use(s: &mut Session, path: &str, p: &Json) -> Result<Option<Json>> {
    use crate::file_guard::Opening;
    if !s.file_protection_enabled() || bool_param(p, "readOnly").unwrap_or(false) {
        return Ok(None);
    }
    let file = std::path::Path::new(path);
    let Some(by) = s.foreign_owner(file) else { return Ok(None) };
    match str_param(p, "inUse") {
        Some("anyway") => {
            s.note_opening(file, Opening::Anyway);
            Ok(None)
        }
        Some(_) => Err(bad("file.open", "`inUse` is \"anyway\"")),
        None => {
            s.ui_requests.push(crate::UiRequest::Dialog("fileInUse".into(), json!({"path": path, "by": by})));
            Ok(Some(json!({"opened": false, "inUse": {"by": by}})))
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn in_use(_s: &mut Session, _path: &str, _p: &Json) -> Result<Option<Json>> {
    Ok(None)
}

/// `file.settleChange`: what to do about a file another program saved while it was open here.
#[cfg(not(target_arch = "wasm32"))]
fn settle_change(s: &mut Session, p: &Json) -> Result<Json> {
    let id = "file.settleChange";
    let path = s.doc()?.path.clone().ok_or_else(|| bad(id, "the workbook has no file yet"))?;
    let file = std::path::Path::new(&path);
    let own = format!("{} (my version)", file.file_stem().unwrap_or_default().to_string_lossy());
    match str_param(p, "keep") {
        Some("mine") => save(s, &json!({"overwrite": true})),
        Some("both") => {
            let free = crate::file_guard::free_name(file, &own).ok_or_else(|| bad(id, "no free name was found for a copy"))?;
            let saved = save(s, &json!({"path": free.to_string_lossy()}))?;
            // A CSV save leaves the workbook on the file it had; that one is the other person's now.
            let d = s.doc_mut()?;
            if d.path.as_deref() == Some(path.as_str()) {
                d.path = Some(free.to_string_lossy().to_string());
                d.disk = crate::file_guard::file_stamp(&free);
                s.sync_file_guards();
            }
            Ok(saved)
        }
        Some("theirs") => {
            let uid = s.doc()?.uid;
            // Out of the way while the file is read, so it isn't taken for open already.
            let d = s.doc_mut()?;
            d.path = None;
            let opened = match open(s, &json!({"path": path, "inUse": "anyway"})) {
                Ok(opened) => opened,
                Err(e) => {
                    // A file that can't be read leaves things as they are.
                    if let Some(d) = s.document_index(uid).and_then(|i| s.docs.get_mut(i)) {
                        d.path = Some(path);
                    }
                    return Err(e);
                }
            };
            let mut mine = None;
            if let Some(i) = s.document_index(uid)
                && let Some(d) = s.docs.get_mut(i)
            {
                if d.is_dirty() {
                    d.title = format!("{own}.xlsx");
                    d.disk = None;
                    mine = Some(d.title.clone());
                } else {
                    s.close_document(i);
                }
            }
            s.sync_file_guards();
            Ok(json!({"path": path, "title": opened["title"], "mine": mine, "opened": true}))
        }
        _ => Err(bad(id, "`keep` is \"mine\", \"theirs\" or \"both\"")),
    }
}

/// `file.recover`: a copy a crash left, or the saved file instead of the work brought back.
#[cfg(not(target_arch = "wasm32"))]
fn recover(s: &mut Session, p: &Json) -> Result<Json> {
    if bool_param(p, "goBack").unwrap_or(false) {
        let d = s.doc()?;
        if d.recovered().is_none() {
            return Err(bad("file.recover", "the workbook isn't one brought back after a crash"));
        }
        let (uid, path) = (d.uid, d.path.clone().ok_or_else(|| bad("file.recover", "the workbook has no saved file to go back to"))?);
        s.doc_mut()?.path = None;
        let opened = open(s, &json!({"path": path, "inUse": "anyway"}));
        if let Some(i) = s.document_index(uid)
            && let Some(d) = s.docs.get_mut(i)
        {
            if opened.is_err() {
                // The kept work is let go of only once the file has been read.
                d.path = Some(path);
            } else {
                d.saved = d.wb.clone();
                // Saved, as far as its copy goes: the next look removes it.
                s.recovery_tick();
                s.close_document(i);
            }
        }
        s.sync_file_guards();
        return opened;
    }
    let id = str_param(p, "id").ok_or_else(|| bad("file.recover", "missing `id`"))?;
    let done = if bool_param(p, "discard").unwrap_or(false) { s.discard_copy(id) } else { s.open_copy(id) };
    done.map_err(EngineError::Other)?;
    ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn recovery_copies(s: &mut Session, _: &Json) -> Result<Json> {
    let seconds = |t: std::time::SystemTime| t.duration_since(std::time::SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let list =
        s.recovery_copies().iter().map(|c| json!({"id": c.id, "title": c.info.title, "savedAt": seconds(c.info.saved_at), "path": c.info.path}));
    Ok(list.collect())
}

#[cfg(target_arch = "wasm32")]
fn settle_change(_s: &mut Session, _p: &Json) -> Result<Json> {
    Err(bad("file.settleChange", "the browser holds no files"))
}

#[cfg(target_arch = "wasm32")]
fn recover(_s: &mut Session, _p: &Json) -> Result<Json> {
    Err(bad("file.recover", "the browser keeps no copies"))
}

#[cfg(target_arch = "wasm32")]
fn recovery_copies(_s: &mut Session, _p: &Json) -> Result<Json> {
    Ok(json!([]))
}

/// Shown when a workbook with a Distinct Count PivotTable value field is saved as .xlsx for the first time (#3336): the
/// file stores a plain Count that only GridCraft's private marker turns back into Distinct Count.
const DISTINCT_COUNT_NOTICE: &str = "This workbook has a PivotTable with a Distinct Count value field. In the .xlsx file it is stored as a plain Count plus a marker that only Gradespace Sheets reads, so Excel's Refresh turns it into a plain count.";

/// Every Distinct Count value field of the workbook, as (sheet, pivot, value) positions.
fn distinct_count_fields(wb: &gridcraft_model::Workbook) -> Vec<(usize, usize, usize)> {
    let mut fields = Vec::new();
    for (si, sheet) in wb.sheets.iter().enumerate() {
        for (pi, pt) in sheet.pivots.iter().enumerate() {
            for (vi, v) in pt.values.iter().enumerate() {
                if v.func == gridcraft_model::PivotFunc::DistinctCount {
                    fields.push((si, pi, vi));
                }
            }
        }
    }
    fields
}

fn save_as(s: &mut Session, p: &Json) -> Result<Json> {
    if str_param(p, "path").is_none() {
        s.ui_requests.push(crate::UiRequest::Dialog("saveAs".into(), json!({})));
        return ok();
    }
    save(s, p)
}

fn save_bytes(s: &mut Session, p: &Json) -> Result<Json> {
    let fmt = str_param(p, "format").unwrap_or("xlsx");
    let d = s.doc()?;
    let name = format!("{}.{fmt}", std::path::Path::new(&d.display_title()).file_stem().and_then(|x| x.to_str()).unwrap_or("Book"));
    // The file name goes into a PivotChart's link to its PivotTable.
    let bytes = crate::io::save_bytes(&d.wb, &name)?;
    if fmt == "xlsx" && !distinct_count_fields(&d.wb).is_empty() {
        s.ui_requests.push(crate::UiRequest::Message(DISTINCT_COUNT_NOTICE.into()));
    }
    Ok(json!({"name": name, "base64": crate::io::base64_encode(&bytes), "bytes": bytes.len()}))
}

/// File › Close closes the active window; the workbook closes with its last window.
fn close(s: &mut Session, p: &Json) -> Result<Json> {
    if !bool_param(p, "document").unwrap_or(false)
        && let Some(id) = s.active_window()
        && let Some(doc) = s.window(id).map(|w| w.doc_uid)
        && s.windows().iter().filter(|w| w.doc_uid == doc).count() > 1
    {
        s.close_window(id);
        return Ok(json!({"closed": true, "document": false}));
    }
    let force = bool_param(p, "force").unwrap_or(false);
    let d = s.doc()?;
    if d.is_dirty() && !force {
        s.ui_requests.push(crate::UiRequest::Dialog("saveChanges".into(), json!({"title": d.display_title()})));
        return Ok(json!({"closed": false, "dirty": true}));
    }
    let i = s.active_index();
    s.close_document(i);
    Ok(json!({"closed": true}))
}

fn export(s: &mut Session, p: &Json, ext: &str) -> Result<Json> {
    let path = str_param(p, "path").ok_or_else(|| bad("file.export", "missing `path`"))?.to_string();
    let d = s.doc()?;
    let wb = (*d.wb).clone();
    if p.get("sheet").is_some() {
        wb.set_active_sheet(target_sheet(s, p)?);
    }
    let target = if path.ends_with(&format!(".{ext}")) { path.clone() } else { format!("{path}.{ext}") };
    let bytes = if ext == "csv" && bool_param(p, "values").unwrap_or(false) {
        crate::io::csv_values_bytes(&wb)?
    } else {
        crate::io::save_bytes(&wb, &target)?
    };
    s.write_file(&target, &bytes)?;
    Ok(json!({"path": target, "bytes": bytes.len()}))
}

fn properties(s: &mut Session, p: &Json) -> Result<Json> {
    edit(s, |cx| {
        let pr = &mut cx.wb.props;
        for (k, slot) in [
            ("title", &mut pr.title),
            ("subject", &mut pr.subject),
            ("author", &mut pr.author),
            ("company", &mut pr.company),
            ("keywords", &mut pr.keywords),
            ("description", &mut pr.description),
        ] {
            if let Some(v) = str_param(p, k) {
                *slot = v.to_string();
            }
        }
        Ok(serde_json::to_value(&cx.wb.props).unwrap_or_default())
    })
}

/// File › Options: reports the workbook-level settings and asks the interface to show its Options
/// page. Nothing changes here; every setting has its own command.
fn options(s: &mut Session, _: &Json) -> Result<Json> {
    s.ui_requests.push(crate::UiRequest::Dialog("options".into(), json!({})));
    let calculation = s.active().map(|d| {
        let c = &d.wb.calc;
        let mode = match c.mode {
            gridcraft_model::CalcMode::Automatic => "automatic",
            gridcraft_model::CalcMode::AutomaticExceptTables => "automaticExceptTables",
            gridcraft_model::CalcMode::Manual => "manual",
        };
        json!({"mode": mode, "iterative": c.iterative, "maxIterations": c.max_iterations, "maxChange": c.max_change, "precisionAsDisplayed": c.precision_as_displayed})
    });
    Ok(json!({"calculation": calculation}))
}

fn activate_window(s: &mut Session, p: &Json) -> Result<Json> {
    let id = match u32_param(p, "index").filter(|_| p.get("window").is_none_or(Json::is_null) && p.get("doc").is_none_or(Json::is_null)) {
        Some(i) => {
            let uid = s.documents().get(i as usize).map(|d| d.uid).ok_or_else(|| bad("window.activate", "no such window"))?;
            s.doc_window(uid).ok_or_else(|| bad("window.activate", "no such window"))?
        }
        None if p.get("window").is_none_or(Json::is_null) && p.get("doc").is_none_or(Json::is_null) => {
            return Err(bad("window.activate", "missing `window`"));
        }
        None => super::extra::window_param(s, "window.activate", p)?,
    };
    s.unhide_window(id);
    ok()
}

fn close_window(s: &mut Session, p: &Json) -> Result<Json> {
    let id = super::extra::window_param(s, "window.close", p)?;
    let doc = s.window(id).map(|w| w.doc_uid).unwrap_or_default();
    if s.windows().iter().filter(|w| w.doc_uid == doc).count() > 1 {
        s.close_window(id);
        return Ok(json!({"closed": true, "document": false}));
    }
    let force = bool_param(p, "force").unwrap_or(false);
    let d = s.documents().iter().find(|d| d.uid == doc).ok_or(crate::EngineError::NoDocument)?;
    if d.is_dirty() && !force {
        let title = d.display_title();
        s.activate_window(id);
        s.ui_requests.push(crate::UiRequest::Dialog("saveChanges".into(), json!({"title": title})));
        return Ok(json!({"closed": false, "dirty": true}));
    }
    s.close_window(id);
    Ok(json!({"closed": true, "document": true}))
}
