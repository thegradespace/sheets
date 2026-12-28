//! The cells on screen for a screen reader (VoiceOver, Narrator, Orca). The grid paints its cells itself, so without this
//! it is one node with nothing in it. Each visible cell with something in it is a node, named by its address, with what it
//! shows as the value and its formula as the description. The active cell is always one, and takes the screen reader's
//! focus while the grid has the keyboard, so moving about reads each cell.

use egui::accesskit::{Node, Rect as NodeRect, Role};

use super::geo::Geo;
use super::{CellRef, MAX_COLS, MAX_ROWS, Rect, Sheet, SheetApp, Workbook};

/// The most cells looked at in a pass; a screen at the smallest zoom shows more, too small to read.
const MAX_CELLS: usize = 6000;

/// The rows or columns on screen: the frozen ones, then those from `first` on, while `at` is before `end`.
fn lines(frozen: u32, first: u32, max: u32, end: f32, span: impl Fn(u32) -> (f32, f32)) -> Vec<u32> {
    let mut out = Vec::new();
    for i in (0..frozen).chain(first.max(frozen)..max) {
        let (from, to) = span(i);
        if from >= end || out.len() >= MAX_CELLS {
            break;
        }
        if to - from > 0.5 {
            out.push(i);
        }
    }
    out
}

fn node_rect(r: Rect) -> NodeRect {
    NodeRect { x0: r.min.x.into(), y0: r.min.y.into(), x1: r.max.x.into(), y1: r.max.y.into() }
}

/// Fills in `node` for cell `c`: its address (with the selection's when that is more than the cell), text and formula.
fn describe(node: &mut Node, wb: &Workbook, sh: &Sheet, sel: &gridcraft_engine::Selection, c: CellRef, text: String) {
    let range = sel.current();
    let mut name = c.to_string();
    if c == sel.active && !range.is_single() && sh.merge_at(c) != Some(range) {
        name = format!("{name}, {range} selected");
    }
    node.set_role(Role::GridCell);
    node.set_label(name);
    node.set_value(text);
    node.set_row_index(c.row as usize);
    node.set_column_index(c.col as usize);
    node.set_selected(sel.ranges.iter().any(|r| r.contains(c)));
    if let Some(formula) = sh.cell(c).and_then(|cell| cell.formula.as_ref())
        && !gridcraft_engine::display::formula_hidden(wb, sh, c)
    {
        node.set_description(format!("Formula ={}", formula.text));
    }
}

/// Describes the cells on screen under the grid's own node. Does nothing unless a screen reader is reading the window.
pub(super) fn show(app: &SheetApp, ctx: &egui::Context, grid: egui::Id, geo: &Geo, sh: &Sheet, wb: &Workbook) {
    let Some(d) = app.session.active() else { return };
    let sel = &d.selection;
    let group = if cfg!(target_os = "macos") { Role::Group } else { Role::Grid };
    let described = ctx.accesskit_node_builder(grid, |node| {
        node.set_role(group);
        node.set_label(sh.name.as_str());
    });
    if described.is_none() {
        return;
    }
    let first = geo.cell_at(sh, geo.cells.min + egui::vec2(geo.frozen_w + 1.0, geo.frozen_h + 1.0));
    let rows = lines(geo.fr, first.row, MAX_ROWS, geo.cells.bottom(), |r| (geo.y(sh, r), geo.y_end(sh, r)));
    let cols = lines(geo.fc, first.col, MAX_COLS, geo.cells.right(), |c| (geo.x(sh, c), geo.x_end(sh, c)));
    let id = |c: CellRef| grid.with(("read cell", c.row, c.col));
    let place = |c: CellRef, text: String| {
        ctx.register_accesskit_parent(id(c), grid);
        let area = sh.merge_at(c).map_or_else(|| geo.cell_rect(sh, c), |m| geo.range_rect(sh, m)).intersect(geo.cells);
        let area = if geo.rtl { geo.mirror_rect(area) } else { area };
        ctx.accesskit_node_builder(id(c), |node| {
            describe(node, wb, sh, sel, c, text);
            if area.is_positive() {
                node.set_bounds(node_rect(area));
            }
        });
    };
    let mut active = false;
    for c in rows.iter().flat_map(|&row| cols.iter().map(move |&col| CellRef { row, col })).take(MAX_CELLS) {
        if sh.merge_at(c).is_some_and(|m| m.start != c) {
            continue;
        }
        let text = gridcraft_engine::display::cell_text(wb, sh, c);
        if c == sel.active || !text.is_empty() {
            active |= c == sel.active;
            place(c, text);
        }
    }
    if !active {
        place(sel.active, gridcraft_engine::display::cell_text(wb, sh, sel.active));
    }
    let keyboard = ctx.memory(|m| m.focused()).is_none_or(|focused| focused == grid);
    if keyboard && app.editor.is_none() && app.dialog.is_none() && !ctx.any_popup_open() {
        ctx.set_accesskit_focus(id(sel.active));
    }
}
