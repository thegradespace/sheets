//! Table slicers in the parts Excel 2013 and later writes, so that a slicer saved here opens in
//! Excel and one from Excel opens here.
//!
//! A slicer is spread over the package: its frame in the sheet's drawing names it
//! (`sle:slicer name`); the sheet's slicer part gives that name its caption, its number of button
//! columns and its cache; the cache, a part of the workbook, says which column of which table it
//! filters. What is selected isn't in any of them: it is the table's own filter on that column.
//! Slicers of PivotTables, and slicers on another sheet than their table, aren't modelled: they
//! are left out with a warning.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use gridcraft_model::{Anchor, FilterCriterion, Sheet, Slicer, Table, Workbook};

use crate::IoError;
use crate::package::Rel;
use crate::read::Ctx;
use crate::write::{NS_MAIN, NS_REL, Out, Rels, XML_DECL};
use crate::xml::esc_attr;

const NS_X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const NS_X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
const REL_SLICER: &str = "http://schemas.microsoft.com/office/2007/relationships/slicer";
const REL_CACHE: &str = "http://schemas.microsoft.com/office/2007/relationships/slicerCache";
const CT_SLICER: &str = "application/vnd.ms-excel.slicer+xml";
const CT_CACHE: &str = "application/vnd.ms-excel.slicerCache+xml";
/// The table a cache filters, in the cache part.
const EXT_TABLE_CACHE: &str = "{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}";
/// The workbook's table slicer caches, and a sheet's table slicers.
const EXT_CACHES: &str = "{46BE6895-7355-4a93-B00E-2C351335B9C9}";
const EXT_SLICERS: &str = "{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}";
/// Height of a slicer's buttons (EMU), as Excel sets it.
const ROW_HEIGHT: u32 = 241_300;
/// Most slicers and slicer caches read from one workbook.
const MAX_SLICERS: usize = 10_000;

// ---------------------------------------------------------------- reading

/// What the workbook and the sheet being read say about slicers.
#[derive(Default)]
pub struct SlicersIn {
    /// Cache name → the table's id in the file and the id of its column. `None`: a PivotTable's.
    caches: HashMap<String, Option<(u32, u32)>>,
    /// Slicer frames in the current sheet's drawing: the slicer's name and where it is.
    pub frames: Vec<(String, Anchor)>,
    /// The current sheet's tables: the id in the file, the ids of the columns, and the name.
    pub tables: Vec<(u32, Vec<u32>, String)>,
}

/// Reads the workbook's slicer caches.
pub fn read_caches(cx: &mut Ctx<'_>, wb_rels: &[Rel]) -> Result<(), IoError> {
    for rel in wb_rels.iter().filter(|r| r.kind == "slicerCache" && !r.external).take(MAX_SLICERS) {
        let Some(x) = cx.optional_xml(&rel.target)? else { continue };
        let Some(name) = x.attr("name") else { continue };
        let table = x
            .child("extLst")
            .and_then(|l| l.kids("ext").find_map(|e| e.child("tableSlicerCache")))
            .and_then(|t| Some((t.attr_u32("tableId")?, t.attr_u32("column")?)));
        cx.slicers.caches.insert(name.to_string(), table);
    }
    Ok(())
}

/// Adds the slicers of the sheet just read, once its drawing and tables are known.
pub fn read_sheet(cx: &mut Ctx<'_>, rels: &[Rel], sheet: &mut Sheet) -> Result<(), IoError> {
    let frames = std::mem::take(&mut cx.slicers.frames);
    let tables = std::mem::take(&mut cx.slicers.tables);
    if frames.is_empty() {
        return Ok(());
    }
    // Name → caption, cache and columns.
    let mut defs: HashMap<String, (String, String, u32)> = HashMap::new();
    for rel in rels.iter().filter(|r| r.kind == "slicer" && !r.external) {
        let Some(x) = cx.optional_xml(&rel.target)? else { continue };
        for s in x.kids("slicer").take(MAX_SLICERS) {
            let Some(name) = s.attr("name") else { continue };
            let cache = s.attr("cache").unwrap_or("").to_string();
            let caption = s.attr("caption").unwrap_or(name).to_string();
            defs.insert(name.to_string(), (caption, cache, s.attr_u32("columnCount").unwrap_or(1).clamp(1, 10)));
        }
    }
    let (mut pivot, mut lost) = (0usize, 0usize);
    for (name, anchor) in frames.into_iter().take(MAX_SLICERS) {
        let Some((caption, cache, columns)) = defs.get(&name) else {
            lost += 1;
            continue;
        };
        let Some((table_id, column_id)) = cx.slicers.caches.get(cache).copied().unwrap_or(None) else {
            pivot += 1;
            continue;
        };
        let at = tables.iter().find(|(id, ..)| *id == table_id).and_then(|(_, cols, table)| {
            let col = cols.iter().position(|c| *c == column_id)?;
            let t = sheet.tables.iter().find(|t| t.name == *table)?;
            Some((t, u32::try_from(col).ok()?, t.columns.get(col)?))
        });
        let Some((table, offset, column)) = at else {
            lost += 1;
            continue;
        };
        let selected = table.filter.iter().find(|(o, _)| *o == offset).and_then(|(_, c)| match c {
            FilterCriterion::Values { values, .. } => Some(values.clone()),
            _ => None,
        });
        let (table, column) = (table.name.clone(), column.name.clone());
        let id = cx.next_object_id();
        sheet.slicers.push(Slicer { id, table, column, caption: caption.clone(), anchor, selected, columns: *columns });
    }
    if pivot > 0 {
        cx.warn(format!("sheet \"{}\": {pivot} PivotTable slicer(s) can't be shown and were left out", sheet.name));
    }
    if lost > 0 {
        cx.warn(format!("sheet \"{}\": {lost} slicer(s) of a table on another sheet were left out", sheet.name));
    }
    Ok(())
}

/// Whether a defined name only reserves a slicer cache's name (`Slicer_Region`, `#N/A`). The
/// writer makes these itself.
pub fn is_cache_name(name: &str, text: &str) -> bool {
    text == "#N/A" && name.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("slicer_"))
}

// ---------------------------------------------------------------- writing

/// Slicers written so far.
#[derive(Default)]
pub struct SlicersOut {
    /// Slicer names in use, in lower case: they are unique in a workbook.
    names: HashSet<String>,
    /// Slicers of the same column share a cache, as in Excel.
    caches: Vec<Cache>,
    parts: u32,
}

struct Cache {
    name: String,
    /// The column's header.
    source: String,
    /// The table's id in the file, and the column's.
    table: u32,
    column: u32,
}

/// A slicer of the sheet being written: its name in the file, its table's place among the tables
/// written and its column's place in the table.
pub struct SlicerOut<'a> {
    pub slicer: &'a Slicer,
    pub name: String,
    table: usize,
    column: usize,
}

/// The slicers of `sheet` that can be written: those whose table is among `tables` and still has
/// their column.
pub fn plan<'a>(sheet: &'a Sheet, tables: &[&Table], out: &mut Out) -> Vec<SlicerOut<'a>> {
    let mut list = Vec::new();
    for slicer in &sheet.slicers {
        let Some(table) = tables.iter().position(|t| t.name.eq_ignore_ascii_case(&slicer.table)) else { continue };
        let Some(column) = tables.get(table).and_then(|t| t.column_index(&slicer.column)) else { continue };
        let base = if slicer.column.trim().is_empty() { "Slicer" } else { slicer.column.trim() };
        let mut name = base.to_string();
        let mut n = 0u32;
        while !out.slicers.names.insert(name.to_lowercase()) {
            n += 1;
            name = format!("{base} {n}");
        }
        list.push(SlicerOut { slicer, name, table, column });
    }
    list
}

/// Writes the sheet's slicer part and returns the `<ext>` of the sheet that names it. `ids` are
/// the ids of the tables written.
pub fn write_sheet(wb: &Workbook, slicers: &[SlicerOut<'_>], ids: &[u32], rels: &mut Rels, out: &mut Out) -> String {
    let mut body = String::new();
    for s in slicers {
        let Some(&table) = ids.get(s.table) else { continue };
        let column = u32::try_from(s.column).unwrap_or(u32::MAX).saturating_add(1);
        let cache = cache_name(wb, &s.slicer.column, table, column, out);
        let _ = write!(body, "<slicer name=\"{}\" cache=\"{}\" caption=\"{}\"", esc_attr(&s.name), esc_attr(&cache), esc_attr(&s.slicer.caption));
        if s.slicer.columns > 1 {
            let _ = write!(body, " columnCount=\"{}\"", s.slicer.columns);
        }
        let _ = write!(body, " rowHeight=\"{ROW_HEIGHT}\"/>");
    }
    if body.is_empty() {
        return body;
    }
    out.slicers.parts += 1;
    let n = out.slicers.parts;
    let part = format!("{XML_DECL}<slicers xmlns=\"{NS_X14}\">{body}</slicers>");
    out.part(&format!("xl/slicers/slicer{n}.xml"), Some(CT_SLICER), part.into_bytes());
    let rid = rels.add_uri(REL_SLICER, &format!("../slicers/slicer{n}.xml"));
    format!(
        "<ext uri=\"{EXT_SLICERS}\" xmlns:x15=\"{NS_X15}\"><x14:slicerList xmlns:x14=\"{NS_X14}\"><x14:slicer r:id=\"{rid}\"/></x14:slicerList></ext>"
    )
}

/// The name of the cache of a table's column: letters, digits and points after `Slicer_`, as Excel
/// makes it, not taken by another cache or a defined name (it is one itself).
fn cache_name(wb: &Workbook, source: &str, table: u32, column: u32, out: &mut Out) -> String {
    if let Some(c) = out.slicers.caches.iter().find(|c| (c.table, c.column) == (table, column)) {
        return c.name.clone();
    }
    let tail: String = source.trim().chars().map(|c| if c.is_alphanumeric() || c == '.' { c } else { '_' }).take(200).collect();
    let base = format!("Slicer_{tail}");
    let mut name = base.clone();
    let mut n = 0u32;
    while out.slicers.caches.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) || wb.names.iter().any(|d| d.name.eq_ignore_ascii_case(&name)) {
        n += 1;
        name = format!("{base}{n}");
    }
    out.slicers.caches.push(Cache { name: name.clone(), source: source.to_string(), table, column });
    name
}

/// Writes the slicer caches; the results are the workbook's `<ext>` and defined names for them.
pub fn write_caches(rels: &mut Rels, out: &mut Out) -> (String, String) {
    let caches = std::mem::take(&mut out.slicers.caches);
    if caches.is_empty() {
        return Default::default();
    }
    let (mut list, mut names) = (String::new(), String::new());
    for (i, Cache { name, source, table, column }) in caches.iter().enumerate() {
        let n = i + 1;
        let part = format!(
            "{XML_DECL}<slicerCacheDefinition xmlns=\"{NS_X14}\" xmlns:x=\"{NS_MAIN}\" name=\"{0}\" sourceName=\"{1}\"><extLst><x:ext uri=\"{EXT_TABLE_CACHE}\" xmlns:x15=\"{NS_X15}\"><x15:tableSlicerCache tableId=\"{table}\" column=\"{column}\"/></x:ext></extLst></slicerCacheDefinition>",
            esc_attr(name),
            esc_attr(source)
        );
        out.part(&format!("xl/slicerCaches/slicerCache{n}.xml"), Some(CT_CACHE), part.into_bytes());
        let rid = rels.add_uri(REL_CACHE, &format!("slicerCaches/slicerCache{n}.xml"));
        let _ = write!(list, "<x14:slicerCache r:id=\"{rid}\"/>");
        let _ = write!(names, "<definedName name=\"{}\">#N/A</definedName>", esc_attr(name));
    }
    let ext = format!(
        "<ext uri=\"{EXT_CACHES}\" xmlns:x15=\"{NS_X15}\"><x15:slicerCaches xmlns:x14=\"{NS_X14}\" xmlns:r=\"{NS_REL}\">{list}</x15:slicerCaches></ext>"
    );
    (ext, names)
}
