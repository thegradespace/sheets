//! Tables filled by a data query (Data › Get Data, or an older database query): the query itself
//! isn't run here, but the table keeps its link to it, so that Refresh still works in Excel.

use super::{HashMap, HashSet, Out, Sheet, Workbook, is_kind};
use gridcraft_model::Table;

/// A table's query being written: what its table part needs.
pub struct QueryOut {
    /// The relationship type and part name for the table part's relationships.
    pub rel: (String, String),
    /// `queryTableFieldId` of each written column.
    pub fields: Vec<Option<u32>>,
}

/// Whether `cols` (the table's columns as written) are the kept query's columns, in order. A
/// heading may have been retyped; a column added, removed or moved ends the link, as its fields
/// would no longer match.
fn same_columns(kept: &[(String, u32, Option<u32>)], cols: &[String]) -> bool {
    let old: HashSet<&str> = kept.iter().map(|k| k.0.as_str()).collect();
    kept.len() == cols.len() && kept.iter().zip(cols).all(|(k, c)| k.0 == *c || !old.contains(c.as_str()))
}

/// Writes the query behind the table `t` of `sheet`, if it has one that still fits it.
pub fn kept_query(wb: &Workbook, sheet: &Sheet, t: &Table, cols: &[String], out: &mut Out) -> Option<QueryOut> {
    let q = sheet.preserved.as_deref()?.queries.iter().find(|q| q.table == t.id)?;
    // The query names one of the workbook's connections; Excel refuses the file without them.
    let connections = wb.preserved.as_deref()?.rels.iter().any(|r| is_kind(r, &["connections"]));
    if !connections || !same_columns(&q.columns, cols) {
        return None;
    }
    // GridCraft numbers a table's columns from 1.
    let ids: HashMap<u32, u32> = q.columns.iter().zip(1..).map(|((_, old, _), new)| (*old, new)).collect();
    let data = with_column_ids(&q.part.data, &ids)?;
    let name = out.kept.claim(&q.part.name);
    out.part(&name, Some(&q.part.content_type), data);
    Some(QueryOut { rel: ("queryTable".into(), format!("/{name}")), fields: q.columns.iter().map(|c| c.2).collect() })
}

/// The query table part `data` with each `tableColumnId` given its new number.
fn with_column_ids(data: &[u8], ids: &HashMap<u32, u32>) -> Option<Vec<u8>> {
    super::write::map_attrs(data, |name, v| {
        if name != b"tableColumnId" {
            return None;
        }
        ids.get(&v.trim().parse().ok()?).map(u32::to_string)
    })
}
