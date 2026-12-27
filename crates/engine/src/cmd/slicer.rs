//! Slicers: on-sheet widgets that filter one column of a table by clicking value tiles.
//!
//! A slicer is a thin front-end over the existing filter machinery: its selection is written as a
//! [`FilterCriterion::Values`] into the sheet's [`AutoFilter`] (over the table's range) and
//! [`super::data::apply_filter`] hides the rows. Creating a slicer (`insert.slicer` /
//! `table.insertSlicer`) selects everything, i.e. applies no filter.

use gridcraft_core::{CellRef, RangeRef};
use gridcraft_model::{Anchor, AnchorMode, AutoFilter, FilterCriterion, Sheet, Slicer, Workbook};
use serde_json::{Value as Json, json};

use super::{
    CommandSpec, EngineError, Result, Session, bad, bool_param, cell_param_on, cmd, edit, f64_param, has_doc, str_param, target_sheet, u32_param,
};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "insert.slicer",
            "Slicer",
            ["Insert", "Filters"],
            None,
            "{table?, column?: \"Region\", columns?: 1, at?: \"H2\", width?, height?}",
            has_doc,
            insert_slicer
        ),
        cmd!(
            "table.insertSlicer",
            "Insert Slicer",
            ["Table", "Tools"],
            None,
            "{table?, column?: \"Region\", columns?: 1, at?, width?, height?}",
            has_doc,
            insert_slicer
        ),
        cmd!("slicer.toggle", "Toggle Slicer Value", [], None, "{slicer?: id, value: \"East\", multi?: false}", has_doc, slicer_toggle),
        cmd!("slicer.selectAll", "Clear Slicer Filter", [], None, "{slicer?: id}", has_doc, slicer_select_all),
        cmd!("slicer.clear", "Clear Slicer Filter", [], None, "{slicer?: id}", has_doc, slicer_select_all),
        cmd!("slicer.delete", "Delete Slicer", [], None, "{slicer?: id}", has_doc, slicer_delete),
    ]
}

/// Distinct, non-blank display values of a table column, in first-seen order. Used to populate a
/// slicer's tiles and to detect "everything selected".
pub fn column_values(wb: &Workbook, sheet: usize, table: &str, column: &str) -> Vec<String> {
    let Some(sh) = wb.sheet(sheet) else { return vec![] };
    let Some(t) = sh.tables.iter().find(|t| t.name.eq_ignore_ascii_case(table)) else { return vec![] };
    let Some(ci) = t.column_index(column) else { return vec![] };
    let Some(dr) = t.data_range() else { return vec![] };
    let col = dr.start.col + ci as u32;
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for row in dr.start.row..=dr.end.row {
        let Some(tile) = super::data::slicer_tile_text(wb, sh, CellRef::new(row, col)) else {
            continue;
        };
        if seen.insert(tile.to_lowercase()) {
            out.push(tile);
        }
    }
    out
}

/// A slicer's tiles as `(value, selected)`, for the UI. `selected` is true for every tile when the
/// slicer has no filter (`selected == None`).
pub fn slicer_items(wb: &Workbook, sheet: usize, sl: &Slicer) -> Vec<(String, bool)> {
    column_values(wb, sheet, &sl.table, &sl.column)
        .into_iter()
        .map(|v| {
            let on = match &sl.selected {
                None => true,
                Some(set) => set.iter().any(|x| x.trim().to_lowercase() == v.trim().to_lowercase()),
            };
            (v, on)
        })
        .collect()
}

/// The table (its place on the sheet) and the column in it that slicer `id` filters.
fn target(sh: &Sheet, id: u32) -> Option<(usize, u32)> {
    let sl = sh.slicers.iter().find(|s| s.id == id)?;
    let ti = sh.tables.iter().position(|t| t.name.eq_ignore_ascii_case(&sl.table))?;
    let ci = sh.tables.get(ti)?.column_index(&sl.column)?;
    Some((ti, u32::try_from(ci).ok()?))
}

/// Replaces the filter on column `col` of table `ti` and hides the rows it leaves out.
///
/// A table is filtered through the sheet's AutoFilter, which takes over the criteria the table was
/// opened with. When the sheet's AutoFilter is on other cells (another table, or a plain list), it
/// is left alone and the table keeps its criteria itself.
fn set_criterion(wb: &mut Workbook, sheet: usize, (ti, col): (usize, u32), criterion: Option<FilterCriterion>) {
    let Some(sh) = wb.sheet_mut(sheet) else { return };
    let Some(t) = sh.tables.get_mut(ti) else { return };
    let range = t.data_range().map_or(t.range, |d| RangeRef::new(t.range.start, d.end));
    // The criteria are saved with the table only while its filter buttons are on.
    t.filter_button |= criterion.is_some();
    let elsewhere = sh.autofilter.as_ref().is_some_and(|af| af.range.start.row != range.start.row || !af.range.intersects(&range));
    if elsewhere {
        t.filter.retain(|(o, _)| *o != col);
        t.filter.extend(criterion.map(|c| (col, c)));
        super::data::apply_filters_over(wb, sheet, range);
        return;
    }
    let kept = std::mem::take(&mut t.filter);
    let af = sh.autofilter.get_or_insert_with(|| AutoFilter { range, criteria: vec![] });
    // The AutoFilter may cover only some of the table's columns: it grows to all of them.
    if let Some(shift) = af.range.start.col.checked_sub(range.start.col).filter(|_| af.range.width() < range.width()) {
        af.range = range;
        for (o, _) in &mut af.criteria {
            *o = o.saturating_add(shift);
        }
    }
    for (o, c) in kept {
        if !af.criteria.iter().any(|(k, _)| *k == o) {
            af.criteria.push((o, c));
        }
    }
    af.criteria.retain(|(o, _)| *o != col);
    af.criteria.extend(criterion.map(|c| (col, c)));
    super::data::apply_filter(wb, sheet);
}

/// Writes the slicer's current selection into its table's filter and re-applies it.
fn reapply_slicer(wb: &mut Workbook, sheet: usize, id: u32) {
    let Some(at) = wb.sheet(sheet).and_then(|sh| target(sh, id)) else { return };
    let selected = wb.sheet(sheet).and_then(|sh| sh.slicers.iter().find(|s| s.id == id)).and_then(|s| s.selected.clone());
    let criterion = selected.map(|values| {
        let identities = values.iter().map(|v| super::data::slicer_identity_token(v)).collect();
        FilterCriterion::Values { values, blanks: false, identities }
    });
    set_criterion(wb, sheet, at, criterion);
}

fn insert_slicer(s: &mut Session, p: &Json) -> Result<Json> {
    // A table named by `table` is found on any sheet, as the other table commands find it, and the slicer goes on that
    // table's sheet. Looked up on the active sheet only, a named table on another sheet gave "Select a cell inside a
    // table first, or pass `table`" although `table` was passed.
    let named = match str_param(p, "table") {
        Some(name) => Some(s.doc()?.wb.table(name).ok_or_else(|| bad("insert.slicer", format!("no table named `{name}`")))?),
        None => None,
    };
    let sheet = match named {
        Some((si, _)) => si,
        None => target_sheet(s, p)?,
    };
    let d = s.doc()?;
    let sh = d.wb.sheet(sheet).ok_or(EngineError::NoDocument)?;
    let t = match named {
        Some((_, ti)) => sh.tables.get(ti),
        None => sh.table_at(d.selection.active),
    }
    .ok_or_else(|| EngineError::Other("Select a cell inside a table first, or pass `table`.".into()))?;
    let column = match str_param(p, "column") {
        Some(c) => t
            .columns
            .iter()
            .find(|tc| tc.name.eq_ignore_ascii_case(c))
            .map(|tc| tc.name.clone())
            .ok_or_else(|| bad("insert.slicer", format!("table has no column `{c}`")))?,
        None => {
            // Default to the active cell's column within the table, else the first column.
            let idx = d.selection.active.col.checked_sub(t.range.start.col).map(|o| o as usize).filter(|o| *o < t.columns.len()).unwrap_or(0);
            t.columns.get(idx).map(|tc| tc.name.clone()).ok_or_else(|| bad("insert.slicer", "the table has no columns"))?
        }
    };
    let table = t.name.clone();
    let at = cell_param_on(s, p, "at", sheet)?
        .unwrap_or_else(|| CellRef::new(t.range.start.row, t.range.end.col.saturating_add(2).min(gridcraft_core::MAX_COLS - 1)));
    let columns = u32_param(p, "columns").unwrap_or(1).clamp(1, 10);
    let width = f64_param(p, "width").unwrap_or(168.0).clamp(60.0, 10000.0) as f32;
    let height = f64_param(p, "height").unwrap_or(200.0).clamp(60.0, 10000.0) as f32;
    let id = d.wb.next_object_id();
    let slicer = Slicer {
        id,
        table,
        column: column.clone(),
        caption: column,
        anchor: Anchor { cell: at, dx: 4.0, dy: 4.0, width, height, mode: AnchorMode::MoveOnly },
        selected: None,
        columns,
    };
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.slicers.push(slicer);
        Ok(json!({"slicer": id}))
    })
}

/// The target slicer: by `slicer` id, else the last one on the active sheet.
fn find_slicer(s: &Session, p: &Json) -> Result<(usize, u32)> {
    let d = s.doc()?;
    let sh = d.wb.active().ok_or(EngineError::NoDocument)?;
    let idx = match u32_param(p, "slicer") {
        Some(id) => sh.slicers.iter().position(|x| x.id == id),
        None => sh.slicers.len().checked_sub(1),
    };
    idx.and_then(|i| sh.slicers.get(i).map(|x| (i, x.id))).ok_or_else(|| bad("slicer", "no slicer on this sheet"))
}

fn slicer_toggle(s: &mut Session, p: &Json) -> Result<Json> {
    let (idx, id) = find_slicer(s, p)?;
    let value = str_param(p, "value").ok_or_else(|| bad("slicer.toggle", "missing `value`"))?.to_string();
    let multi = bool_param(p, "multi").unwrap_or(false);
    let sheet = s.doc()?.wb.active_sheet();
    let (table, column, current) = {
        let d = s.doc()?;
        let sl = d.wb.active().and_then(|sh| sh.slicers.get(idx)).ok_or_else(|| bad("slicer.toggle", "no slicer"))?;
        (sl.table.clone(), sl.column.clone(), sl.selected.clone())
    };
    let all = column_values(&s.doc()?.wb, sheet, &table, &column);
    let trimmed_val = value.trim();
    if !all.iter().any(|v| v.trim().to_lowercase() == trimmed_val.to_lowercase()) {
        return Err(bad("slicer.toggle", "value is not in the column"));
    }
    let dedup_tiles = |items: Vec<String>| -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for item in items {
            let t = item.trim();
            if !t.is_empty() && seen.insert(t.to_lowercase()) {
                out.push(t.to_string());
            }
        }
        out
    };
    let normalized_current = current.map(dedup_tiles);
    let new_selected: Option<Vec<String>> = if multi {
        let mut set: Vec<String> = normalized_current.unwrap_or_else(|| all.clone());
        let before = set.len();
        set.retain(|x| x.trim().to_lowercase() != trimmed_val.to_lowercase());
        if set.len() == before {
            set.push(trimmed_val.to_string());
        }
        // Everything selected is the same as no filter.
        if set.len() == all.len() && all.iter().all(|a| set.iter().any(|x| x.trim().to_lowercase() == a.trim().to_lowercase())) {
            None
        } else {
            Some(set)
        }
    } else {
        // Single click: show only this value; clicking the sole selected value clears the filter.
        match &normalized_current {
            Some(set) if set.len() == 1 && set.iter().any(|x| x.trim().to_lowercase() == trimmed_val.to_lowercase()) => None,
            _ => Some(vec![trimmed_val.to_string()]),
        }
    };
    edit(s, |cx| {
        if let Some(sl) = cx.sheet_mut(sheet)?.slicers.get_mut(idx) {
            sl.selected = new_selected;
        }
        reapply_slicer(&mut cx.wb, sheet, id);
        cx.structural = true;
        Ok(Json::Null)
    })
}

fn slicer_select_all(s: &mut Session, p: &Json) -> Result<Json> {
    let (idx, id) = find_slicer(s, p)?;
    let sheet = s.doc()?.wb.active_sheet();
    edit(s, |cx| {
        if let Some(sl) = cx.sheet_mut(sheet)?.slicers.get_mut(idx) {
            sl.selected = None;
        }
        reapply_slicer(&mut cx.wb, sheet, id);
        cx.structural = true;
        Ok(Json::Null)
    })
}

fn slicer_delete(s: &mut Session, p: &Json) -> Result<Json> {
    let (_, id) = find_slicer(s, p)?;
    let sheet = s.doc()?.wb.active_sheet();
    let at = s.doc()?.wb.active().and_then(|sh| target(sh, id));
    edit(s, |cx| {
        cx.sheet_mut(sheet)?.slicers.retain(|x| x.id != id);
        // Its filter goes with it, unless another slicer filters the same column.
        if let Some(at) = at
            && !cx.wb.sheet(sheet).is_some_and(|sh| sh.slicers.iter().any(|o| target(sh, o.id) == Some(at)))
        {
            set_criterion(&mut cx.wb, sheet, at, None);
        }
        cx.structural = true;
        Ok(Json::Null)
    })
}
