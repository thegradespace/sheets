//! What a sparkline plots: its values and dates off the sheet, and its settings as colours the
//! screen and the printed page draw alike.

use std::collections::HashMap;

use gridcraft_chart::{Rgba, SparklineSpec};
use gridcraft_core::Value;
use gridcraft_formula::{Expr, RefKind, SheetSel, parse};
use gridcraft_model::{Color, Sparkline, SparklineAxis, SparklineEmpty, SparklineKind, SparklineLook, Workbook};

/// Most points one sparkline plots.
const MAX_POINTS: usize = 10_000;

/// The lowest and highest value of each sparkline group on a sheet, worked out once per paint.
#[derive(Default)]
pub struct SparklineCache {
    ranges: HashMap<u32, Option<(f64, f64)>>,
}

/// The value of each cell `source` names, in order, leaving out hidden rows and columns unless
/// `hidden` is set.
fn numbers(wb: &Workbook, sheet: usize, sp: &Sparkline, source: &str, hidden: bool) -> Vec<Option<f64>> {
    let values = match gridcraft_calc::evaluate(wb, sheet, sp.cell, source) {
        Value::Array(a) => a.iter().take(MAX_POINTS).map(Value::as_f64).collect(),
        v => vec![v.as_f64()],
    };
    if hidden {
        return values;
    }
    let Ok(Expr::Ref(r)) = parse(source.trim().trim_start_matches('=')) else { return values };
    let home = match &r.sheet {
        SheetSel::Current => Some(sheet),
        SheetSel::Named(n) => wb.sheet_index(n),
        SheetSel::Span(..) => None,
    };
    let Some(sh) = home.and_then(|i| wb.sheet(i)).filter(|_| matches!(r.kind, RefKind::Cell(_) | RefKind::Range(..))) else { return values };
    let area = r.range();
    // The array runs along each row in turn; a trimmed or refused one no longer lines up.
    if area.count().min(MAX_POINTS as u64) != values.len() as u64 {
        return values;
    }
    let width = u64::from(area.width()).max(1);
    let shown = |i: usize| {
        let (row, col) = ((i as u64 / width) as u32, (i as u64 % width) as u32);
        !sh.is_row_hidden(area.start.row.saturating_add(row)) && !sh.is_col_hidden(area.start.col.saturating_add(col))
    };
    values.into_iter().enumerate().filter(|(i, _)| shown(*i)).map(|(_, v)| v).collect()
}

fn span(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.filter(|v| v.is_finite()).fold(None, |acc, v| Some(acc.map_or((v, v), |(lo, hi): (f64, f64)| (lo.min(v), hi.max(v)))))
}

/// Everything needed to draw `sp`. `fallback` is the line's colour when the sparkline names none.
pub fn sparkline_spec(wb: &Workbook, sheet: usize, sp: &Sparkline, fallback: [u8; 3], cache: &mut SparklineCache) -> SparklineSpec {
    let opaque = |[r, g, b]: [u8; 3]| -> Rgba { [r, g, b, 255] };
    let color = opaque(sp.color.resolve(&wb.theme).unwrap_or(fallback));
    let Some(look) = sp.look.as_deref() else {
        let mut spec = SparklineSpec::plain(sp.kind, numbers(wb, sheet, sp, &sp.source, true), color, sp.markers);
        spec.negative = (sp.kind != SparklineKind::Line).then_some(gridcraft_chart::SPARKLINE_DOWN);
        return spec;
    };
    let pick = |on: bool, c: Option<Color>| on.then(|| c.and_then(|c| c.resolve(&wb.theme)).map_or(color, opaque));
    let mut spec = SparklineSpec::plain(sp.kind, numbers(wb, sheet, sp, &sp.source, look.show_hidden), color, false);
    spec.markers = pick(sp.markers, look.color_markers);
    spec.high = pick(look.show_high, look.color_high);
    spec.low = pick(look.show_low, look.color_low);
    spec.first = pick(look.show_first, look.color_first);
    spec.last = pick(look.show_last, look.color_last);
    spec.negative = pick(look.show_negative, look.color_negative);
    spec.axis = look.show_axis.then(|| look.color_axis.and_then(|c| c.resolve(&wb.theme)).map_or([0, 0, 0, 255], opaque));
    // Points are 1/72 inch; the sheet is drawn at 96 to the inch.
    spec.width = look.weight.map_or(1.0, |w| (w * 96.0 / 72.0) as f32);
    spec.span_gaps = look.empty == SparklineEmpty::Span;
    if look.empty == SparklineEmpty::Zero {
        spec.values.iter_mut().for_each(|v| *v = v.or(Some(0.0)));
    }
    spec.right_to_left = look.right_to_left;
    spec.dates = look.dates.as_deref().map(|d| numbers(wb, sheet, sp, d, look.show_hidden));
    let mut end = |axis: SparklineAxis, pick: fn((f64, f64)) -> f64| match axis {
        SparklineAxis::Own => None,
        SparklineAxis::Fixed(v) => Some(v),
        SparklineAxis::Group => group_span(wb, sheet, look, cache).map(pick),
    };
    spec.min = end(look.min, |s| s.0);
    spec.max = end(look.max, |s| s.1);
    spec
}

fn group_span(wb: &Workbook, sheet: usize, look: &SparklineLook, cache: &mut SparklineCache) -> Option<(f64, f64)> {
    if let Some(known) = cache.ranges.get(&look.group) {
        return *known;
    }
    let members = wb.sheet(sheet).map(|s| s.sparklines.as_slice()).unwrap_or_default();
    let same = members.iter().filter_map(|sp| sp.look.as_ref().filter(|l| l.group == look.group).map(|l| (sp, l)));
    let found = span(same.flat_map(|(sp, l)| numbers(wb, sheet, sp, &sp.source, l.show_hidden).into_iter().flatten()));
    cache.ranges.insert(look.group, found);
    found
}
