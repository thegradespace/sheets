//! Links to other workbooks (`xl/externalLinks`): what they hold is read into
//! [`Workbook::links`], and a link changed since is written afresh over its kept part.

use gridcraft_core::{CellError, CellRef, Value};
use gridcraft_model::{Cell, LinkedBook, LinkedSheet};

use super::*;
use crate::xml::{El, esc};

const CT_EXTERNAL_LINK: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml";
const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// The relationship ids of the kept links, in the order formulas number them.
fn link_ids(p: &Preserved) -> Vec<String> {
    let Some(e) = p.elements.iter().find(|e| e.slot == "externalReferences") else { return vec![] };
    let Ok(x) = xml::parse(e.xml.as_bytes()) else { return vec![] };
    x.kids("externalReference").filter_map(|r| r.attr("id").map(str::to_string)).collect()
}

/// Reads the kept links of `wb` into its [`Workbook::links`].
pub fn read_links(wb: &mut Workbook) {
    let Some(p) = wb.preserved.clone() else { return };
    let books = link_ids(&p).into_iter().map(|id| {
        let part = p.rels.iter().find(|r| r.id == id).and_then(|r| p.parts.iter().find(|q| normalize(&q.name) == normalize(&r.target)));
        part.map(read_book).unwrap_or_default()
    });
    wb.links = Arc::new(books.collect());
}

fn read_book(part: &PreservedPart) -> LinkedBook {
    let kept = LinkedBook { part: Some(part.name.clone()), ..LinkedBook::default() };
    let Ok(x) = xml::parse(&part.data) else { return kept };
    let Some(b) = x.child("externalBook") else { return kept };
    let target = b.attr("id").and_then(|id| part.rels.iter().find(|r| r.id == id)).map(|r| r.target.clone()).unwrap_or_default();
    let names = b.child("sheetNames").map(|e| e.kids("sheetName").map(|s| s.attr("val").unwrap_or("").to_string()).collect::<Vec<_>>());
    let mut sheets: Vec<LinkedSheet> = names.unwrap_or_default().into_iter().map(|name| LinkedSheet { name, cells: None }).collect();
    for data in b.child("sheetDataSet").into_iter().flat_map(|e| e.kids("sheetData")) {
        let Some(sheet) = data.attr_u32("sheetId").and_then(|i| sheets.get_mut(i as usize)) else { continue };
        let mut cells = Sheet::new(sheet.name.clone());
        for c in data.kids("row").flat_map(|r| r.kids("cell")) {
            if let Some(at) = c.attr("r").and_then(CellRef::parse) {
                cells.set_cell(at, Cell::value(read_value(c)));
            }
        }
        sheet.cells = Some(Arc::new(cells));
    }
    let defined = b.child("definedNames").into_iter().flat_map(|e| e.kids("definedName"));
    let names = defined.filter_map(|n| Some((n.attr("name")?.to_string(), n.attr("refersTo")?.to_string()))).collect();
    LinkedBook { target, sheets, names, ..kept }
}

fn read_value(c: &El) -> Value {
    let v = c.child("v").map(|v| v.text.as_str()).unwrap_or_default();
    match c.attr("t") {
        Some("str") => Value::text(v),
        Some("b") => Value::Bool(matches!(v.trim(), "1" | "true")),
        Some("e") => Value::Error(CellError::ALL.iter().copied().find(|e| e.as_str().eq_ignore_ascii_case(v.trim())).unwrap_or(CellError::Ref)),
        _ => v.trim().parse().map(Value::number).unwrap_or(Value::Empty),
    }
}

fn book_xml(book: &LinkedBook) -> String {
    let mut x = format!("{XML_DECL}<externalLink xmlns=\"{NS_MAIN}\"><externalBook xmlns:r=\"{NS_REL}\" r:id=\"rId1\">");
    if !book.sheets.is_empty() {
        x.push_str("<sheetNames>");
        for s in &book.sheets {
            let _ = write!(x, "<sheetName val=\"{}\"/>", esc_attr(&s.name));
        }
        x.push_str("</sheetNames>");
    }
    if !book.names.is_empty() {
        x.push_str("<definedNames>");
        for (name, refers) in &book.names {
            let _ = write!(x, "<definedName name=\"{}\" refersTo=\"{}\"/>", esc_attr(name), esc_attr(refers));
        }
        x.push_str("</definedNames>");
    }
    let read = || book.sheets.iter().enumerate().filter_map(|(i, s)| Some((i, s.cells.as_deref()?)));
    if read().next().is_some() {
        x.push_str("<sheetDataSet>");
        for (i, cells) in read() {
            let _ = write!(x, "<sheetData sheetId=\"{i}\">");
            let mut row = None;
            for (at, cell) in cells.cells.iter() {
                if row != Some(at.row) {
                    if row.is_some() {
                        x.push_str("</row>");
                    }
                    let _ = write!(x, "<row r=\"{}\">", u64::from(at.row) + 1);
                    row = Some(at.row);
                }
                write_value(&mut x, at, &cell.value);
            }
            if row.is_some() {
                x.push_str("</row>");
            }
            x.push_str("</sheetData>");
        }
        x.push_str("</sheetDataSet>");
    }
    x.push_str("</externalBook></externalLink>");
    x
}

fn write_value(x: &mut String, at: CellRef, v: &Value) {
    let (t, v) = match v {
        Value::Number(n) => ("", xml::num(*n)),
        Value::Text(t) => (" t=\"str\"", esc(t)),
        Value::Bool(b) => (" t=\"b\"", u8::from(*b).to_string()),
        Value::Error(e) => (" t=\"e\"", esc(e.as_str())),
        _ => return,
    };
    let _ = write!(x, "<cell r=\"{}\"{t}><v>{v}</v></cell>", at.a1());
}

/// What `wb` keeps for saving, with the links changed since they were read written afresh.
/// `None` when none changed.
pub fn with_links(wb: &Workbook) -> Option<Preserved> {
    let old = wb.preserved.as_deref();
    let ids = old.map(link_ids).unwrap_or_default();
    let part_of = |id: &String| old.and_then(|p| p.rels.iter().find(|r| r.id == *id)).map(|r| normalize(&r.target));
    let kept: Vec<Option<String>> = wb.links.iter().map(|b| b.part.as_deref().map(normalize)).collect();
    if kept.len() == ids.len() && kept.iter().zip(&ids).all(|(k, id)| k.is_some() && *k == part_of(id)) {
        return None;
    }
    let mut p = old.cloned().unwrap_or_default();
    let still = |id: &String| kept.contains(&part_of(id));
    // Links gone or changed leave with their parts.
    for id in ids.iter().filter(|id| !still(id)) {
        let gone = part_of(id);
        p.parts.retain(|q| Some(normalize(&q.name)) != gone);
        p.rels.retain(|r| r.id != *id);
    }
    p.elements.retain(|e| e.slot != "externalReferences");
    let mut refs = String::new();
    let mut n = 0u32;
    for (book, part) in wb.links.iter().zip(&kept) {
        let id = match part.as_ref().and_then(|k| ids.iter().find(|id| part_of(id).as_ref() == Some(k))) {
            Some(id) => id.clone(),
            None => {
                let (name, id) = loop {
                    n = n.saturating_add(1);
                    let (name, id) = (format!("xl/externalLinks/externalLink{n}.xml"), format!("rIdLink{n}"));
                    if !p.parts.iter().any(|q| normalize(&q.name) == normalize(&name)) && !p.rels.iter().any(|r| r.id == id) {
                        break (name, id);
                    }
                };
                let target =
                    PreservedRel { id: "rId1".into(), rel_type: format!("{NS_REL}/externalLinkPath"), target: book.target.clone(), external: true };
                p.parts.push(PreservedPart {
                    name: name.clone(),
                    content_type: CT_EXTERNAL_LINK.into(),
                    data: book_xml(book).into_bytes().into(),
                    rels: vec![target],
                    ..PreservedPart::default()
                });
                p.rels.push(PreservedRel { id: id.clone(), rel_type: format!("{NS_REL}/externalLink"), target: name, external: false });
                id
            }
        };
        let _ = write!(refs, "<externalReference r:id=\"{}\"/>", esc_attr(&id));
    }
    if !refs.is_empty() {
        let xml = format!("<externalReferences xmlns:r=\"{NS_REL}\">{refs}</externalReferences>");
        p.elements.push(PreservedXml { slot: "externalReferences".into(), xml });
    }
    Some(p)
}
