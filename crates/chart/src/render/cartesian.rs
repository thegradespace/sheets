use super::format::{Labeler, beside_point, draw_error_bars, draw_label, draw_point_markers, draw_series_line, inside};
use super::frame::{Bx, CatAxis, ValAxis, frame, on, value_range};
use super::legend::cat_label;
use super::lines::{decimate_area, draw_markers};
use super::trend::{draw_trend_labels, draw_trendlines, max_backward, max_forward, max_forward_slots, supports_trendline};
use super::{
    Chart, ChartData, ChartKind, Ctx, Fmt, HAlign, LABEL_SIZE, MAX_CATS, MAX_LABELS, MAX_LINE_PTS, MAX_MARKERS, MIN_BAR_PX, Prim, Rgba, Scale,
    SeriesData, TEXT, VAlign, WHITE, axis_scale, clean, limited,
};
use gridcraft_model::{ChartAxes, LabelPosition};

// ---------------------------------------------------------------- cartesian (column/bar/line/area/combo)

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fam {
    Col,
    ColStack,
    Col100,
    Line,
    LineStack,
    Line100,
    Area,
    AreaStack,
    Area100,
}

/// Stack accumulator: (axis, family) key with positive and negative running sums.
type Stack = ((bool, Fam), Vec<f64>, Vec<f64>);

fn family(k: ChartKind) -> Fam {
    use ChartKind::*;
    match k {
        ColumnStacked | BarStacked => Fam::ColStack,
        ColumnStacked100 | BarStacked100 => Fam::Col100,
        Line | LineMarkers | Scatter | ScatterLines | Radar | Stock => Fam::Line,
        LineStacked => Fam::LineStack,
        LineStacked100 | LineStacked100Markers => Fam::Line100,
        Area => Fam::Area,
        AreaStacked => Fam::AreaStack,
        AreaStacked100 => Fam::Area100,
        _ => Fam::Col,
    }
}

/// Families stacked to 100%: each category's values are shares of its total.
fn is_100(f: Fam) -> bool {
    matches!(f, Fam::Col100 | Fam::Line100 | Fam::Area100)
}

fn is_col(f: Fam) -> bool {
    matches!(f, Fam::Col | Fam::ColStack | Fam::Col100)
}

fn is_line(f: Fam) -> bool {
    matches!(f, Fam::Line | Fam::LineStack | Fam::Line100)
}

/// Line kinds that draw a marker at each point.
fn has_markers(k: ChartKind) -> bool {
    matches!(k, ChartKind::LineMarkers | ChartKind::LineStacked100Markers)
}

/// Stroke widths for explicitly selected Excel chart styles.
fn line_style_width(style: u32) -> f32 {
    match style {
        1 => 3.0,
        9 => 5.0,
        _ => 2.25,
    }
}

/// Bars that fall into one pixel column, merged: extent along the category axis (`a0..=a1`, the
/// bars' start positions) and along the value axis (`lo..hi`).
struct BarRun {
    bucket: f32,
    a0: f32,
    a1: f32,
    lo: f32,
    hi: f32,
    /// More than one bar was merged.
    merged: bool,
}

impl BarRun {
    /// Starts a single-bar run at `pos` spanning `lo..hi`.
    fn new(pos: f32, lo: f32, hi: f32) -> Self {
        BarRun { bucket: pos.floor(), a0: pos, a1: pos, lo, hi, merged: false }
    }
    /// Whether `lo..hi` touches the run's value span; a disjoint bar would be joined by a filled gap.
    fn touches(&self, lo: f32, hi: f32) -> bool {
        lo <= self.hi && hi >= self.lo
    }
    /// Extends the merged run to cover `pos` and `lo..hi`.
    fn add(&mut self, pos: f32, lo: f32, hi: f32) {
        self.merged = true;
        self.a0 = self.a0.min(pos);
        self.a1 = self.a1.max(pos);
        self.lo = self.lo.min(lo);
        self.hi = self.hi.max(hi);
    }
    /// `band` is the part of the pixel column reserved for this series (`start`, `len`): in a
    /// clustered chart a merged run stays inside it, so the other series keep a visible strip.
    fn draw(&self, ctx: &mut Ctx, bw: f32, horizontal: bool, color: Rgba, band: Option<(f32, f32)>) {
        let (a0, along) = match band {
            Some((start, len)) if self.merged => (self.bucket + start, len),
            _ => (self.a0, self.a1 - self.a0 + bw),
        };
        if horizontal {
            ctx.rect(self.lo, a0, self.hi - self.lo, along, color, None);
        } else {
            ctx.rect(a0, self.lo, along, self.hi - self.lo, color, None);
        }
    }
}

/// Whether bars of width `bw` are merged per pixel column (never when they carry data labels).
fn merge_hairlines(bw: f32, labels_on: bool) -> bool {
    bw < MIN_BAR_PX && !labels_on
}

/// Draws the bars of one series: a rectangle each, or, for hairline bars, one merged [`BarRun`]
/// per pixel column.
struct BarSink {
    run: Option<BarRun>,
    bw: f32,
    horizontal: bool,
    color: Rgba,
    stroke: Option<(Rgba, f32)>,
    nslots: f32,
    k: f32,
    /// Colour of the next bar when it is formatted on its own.
    own: Option<Rgba>,
}

impl BarSink {
    /// Creates a bar emitter for series slot `k` of `nslots`.
    fn new(bw: f32, horizontal: bool, color: Rgba, stroke: Option<(Rgba, f32)>, nslots: f32, k: f32) -> Self {
        BarSink { run: None, bw, horizontal, color, stroke, nslots, k, own: None }
    }
    /// Start of this series' slot along the category axis, for the category centered at `c`.
    fn pos(&self, c: f32) -> f32 {
        if self.horizontal { c + self.nslots * self.bw / 2.0 - (self.k + 1.0) * self.bw } else { c - self.nslots * self.bw / 2.0 + self.k * self.bw }
    }
    /// This series' strip of a pixel column (offset, length) when the columns hold several
    /// clustered series, in the direction the slots run.
    fn band(&self) -> Option<(f32, f32)> {
        (self.nslots > 1.0).then(|| {
            let idx = if self.horizontal { self.nslots - 1.0 - self.k } else { self.k };
            (idx / self.nslots, 1.0 / self.nslots)
        })
    }
    /// Draws the bar at category center `c` spanning `lo..lo + len` on the value axis, or, when
    /// `merge` is set, adds it to the current run.
    fn bar(&mut self, ctx: &mut Ctx, merge: bool, c: f32, lo: f32, len: f32) {
        let pos = self.pos(c);
        let band = self.band();
        if !merge {
            let (x, y, w, h) = if self.horizontal { (lo, pos, len, self.bw) } else { (pos, lo, self.bw, len) };
            // Omit the outline when a bar is no wider/taller than the stroke, so the inner fill never disappears.
            let stroke = self.stroke.filter(|(_, sw)| w > *sw && h > *sw);
            ctx.rect(x, y, w, h, self.own.unwrap_or(self.color), stroke);
            return;
        }
        match &mut self.run {
            Some(m) if m.bucket == pos.floor() && m.touches(lo, lo + len) => m.add(pos, lo, lo + len),
            run => {
                if let Some(m) = run.replace(BarRun::new(pos, lo, lo + len)) {
                    m.draw(ctx, self.bw, self.horizontal, self.color, band);
                }
            }
        }
    }
    /// Flushes any pending hairline bar run at the end of the series.
    fn finish(self, ctx: &mut Ctx) {
        let band = self.band();
        if let Some(m) = self.run {
            m.draw(ctx, self.bw, self.horizontal, self.color, band);
        }
    }
}

fn series_spans(data: &ChartData, fams: &[Fam], sec: &[bool], ncat: usize) -> Vec<Vec<Option<(f64, f64)>>> {
    // Totals for 100% stacking, per axis and family (100% columns, lines and areas stack apart).
    let mut totals: Vec<((bool, Fam), Vec<f64>)> = Vec::new();
    for (i, s) in data.series.iter().enumerate() {
        let fam = fams.get(i).copied().unwrap_or(Fam::Col);
        if is_100(fam) {
            let key = (sec.get(i).copied().unwrap_or(false), fam);
            let p = match totals.iter().position(|(k, _)| *k == key) {
                Some(p) => p,
                None => {
                    totals.push((key, vec![0.0; ncat]));
                    totals.len() - 1
                }
            };
            for (j, v) in s.values.iter().take(ncat).enumerate() {
                if let (Some(v), Some(t)) = (v, totals.get_mut(p).and_then(|(_, t)| t.get_mut(j))) {
                    *t += v.abs();
                }
            }
        }
    }
    // A value's share of its category's total, for the 100% families.
    let share = |key: (bool, Fam), j: usize, v: f64| {
        let t = totals.iter().find(|(k, _)| *k == key).and_then(|(_, t)| t.get(j)).copied().unwrap_or(0.0);
        if t > 0.0 { v / t } else { 0.0 }
    };
    // Stack accumulators keyed by (axis, family): positive and negative running sums.
    let mut stacks: Vec<Stack> = Vec::new();
    let mut spans: Vec<Vec<Option<(f64, f64)>>> = Vec::with_capacity(data.series.len());
    for (i, s) in data.series.iter().enumerate() {
        let fam = fams.get(i).copied().unwrap_or(Fam::Col);
        let a = sec.get(i).copied().unwrap_or(false);
        let stacked = matches!(fam, Fam::ColStack | Fam::Col100 | Fam::LineStack | Fam::Line100 | Fam::AreaStack | Fam::Area100);
        let key = (a, fam);
        let si = if stacked {
            match stacks.iter().position(|(k, _, _)| *k == key) {
                Some(p) => Some(p),
                None => {
                    stacks.push((key, vec![0.0; ncat], vec![0.0; ncat]));
                    Some(stacks.len() - 1)
                }
            }
        } else {
            None
        };
        // A series without values has no spans: 255 empty series over 20,000 categories would
        // otherwise fill ~5 million entries.
        let n = if s.values.is_empty() { 0 } else { ncat };
        let mut row = Vec::with_capacity(n);
        for j in 0..n {
            let v = s.values.get(j).copied().flatten();
            let span = match (si.and_then(|p| stacks.get_mut(p)), fam) {
                (Some((_, pos, neg)), Fam::ColStack | Fam::Col100) => v.and_then(|v| {
                    let v = if fam == Fam::Col100 { share(key, j, v) } else { v };
                    let acc = if v >= 0.0 { pos.get_mut(j) } else { neg.get_mut(j) }?;
                    let base = *acc;
                    *acc += v;
                    Some((base, *acc))
                }),
                (Some((_, pos, _)), _) => {
                    let v = v.unwrap_or(0.0);
                    let v = if is_100(fam) { share(key, j, v) } else { v };
                    pos.get_mut(j).map(|acc| {
                        let base = *acc;
                        *acc = clean(*acc + v);
                        (base, *acc)
                    })
                }
                (None, _) => v.map(|v| (0.0, v)),
            };
            row.push(span);
        }
        spans.push(row);
    }

    spans
}

/// How far a point's error bars move with the stack it stands on: the top of its span less its
/// own value.
fn stack_shift(s: &SeriesData, row: &[Option<(f64, f64)>], j: usize) -> f64 {
    match (row.get(j).copied().flatten(), s.values.get(j).copied().flatten()) {
        (Some((_, top)), Some(v)) => top - v,
        _ => 0.0,
    }
}

fn axis_scales(data: &ChartData, fams: &[Fam], sec: &[bool], spans: &[Vec<Option<(f64, f64)>>], formats: &ChartAxes) -> Vec<(Scale, Fmt)> {
    // Axis scales.
    let mut axes: Vec<(Scale, Fmt)> = Vec::new();
    for axis in [false, true] {
        let members: Vec<usize> = (0..data.series.len()).filter(|i| sec.get(*i).copied().unwrap_or(false) == axis).collect();
        if members.is_empty() {
            continue;
        }
        let force_zero = members.iter().any(|i| fams.get(*i).is_some_and(|f| !is_line(*f)));
        let all100 = members.iter().all(|i| fams.get(*i).is_some_and(|f| is_100(*f)));
        let range = value_range(members.iter().flat_map(|i| {
            let line = fams.get(*i).is_some_and(|f| is_line(*f));
            // Lines contribute only their top value, bars both ends (no per-point `Vec`).
            spans.get(*i).into_iter().flatten().flatten().flat_map(move |(b, t)| [*b, *t].into_iter().skip(usize::from(line)))
        }));
        // The axis makes room for error bars too.
        let bars = value_range(members.iter().filter(|i| fams.get(**i).is_some_and(|f| !is_100(*f))).flat_map(|i| {
            let row = spans.get(*i).map(Vec::as_slice).unwrap_or(&[]);
            data.series.get(*i).into_iter().flat_map(move |s| {
                let ends = s.error_bars.iter().filter(|e| !e.horizontal).flat_map(|e| [&e.low, &e.high]);
                ends.flat_map(move |v| v.iter().take(row.len()).enumerate().filter_map(move |(j, v)| v.map(|v| v + stack_shift(s, row, j))))
            })
        }));
        let (lo, hi) = range.into_iter().chain(bars).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or((0.0, 0.0));
        let format = if axis { &formats.y2 } else { &formats.y };
        let own = format.number_format.as_deref();
        let (scale, fmt) = if all100 {
            let min = if lo < -1e-9 { -1.0 } else { 0.0 };
            let max = if hi > 1e-9 || lo >= -1e-9 { 1.0 } else { 0.0 };
            (limited(Scale { min, max, step: 0.2, ..Scale::default() }, format), Fmt::new(own.unwrap_or("0%")))
        } else {
            let above_zero = |i: &usize| spans.get(*i).into_iter().flatten().flatten().flat_map(|(b, t)| [*b, *t]).filter(|v| *v > 0.0);
            let lowest = format.log_base.and_then(|_| members.iter().flat_map(above_zero).reduce(f64::min));
            let code = members.first().and_then(|i| data.series.get(*i)).map(|s| s.number_format.as_str()).unwrap_or("General");
            (axis_scale(lo, hi, force_zero, lowest, format), Fmt::new(own.unwrap_or(code)))
        };
        axes.push((scale, fmt));
        if !axis && sec.iter().all(|s| !s) {
            break;
        }
    }
    axes
}

fn column_slots(fams: &[Fam], sec: &[bool]) -> (Vec<usize>, f32) {
    // Column slots: each clustered series gets one, each stack group shares one.
    let mut slot_keys: Vec<(bool, Fam, usize)> = Vec::new();
    let mut slot_of = vec![0usize; fams.len()];
    for (i, f) in fams.iter().enumerate() {
        if !is_col(*f) {
            continue;
        }
        let a = sec.get(i).copied().unwrap_or(false);
        let key = if *f == Fam::Col { (a, *f, i) } else { (a, *f, usize::MAX) };
        let k = match slot_keys.iter().position(|k| *k == key) {
            Some(p) => p,
            None => {
                slot_keys.push(key);
                slot_keys.len() - 1
            }
        };
        if let Some(s) = slot_of.get_mut(i) {
            *s = k;
        }
    }
    (slot_of, slot_keys.len().max(1) as f32)
}

/// Where a column's or bar's label goes: the pixels its bar starts and ends at along the value
/// axis, and the middle of the bar across it.
struct BarLabel {
    place: Option<LabelPosition>,
    stacked: bool,
    horizontal: bool,
    base: f32,
    end: f32,
    across: f32,
    fill: Rgba,
}

/// A column's or bar's value: inside the bar for a stack or where the file says so, else past its end.
fn bar_label(ctx: &mut Ctx, at: &BarLabel, v: f64, text: &str) {
    let (lo, hi) = (at.base.min(at.end), at.base.max(at.end));
    let inside = match at.place {
        Some(LabelPosition::Center | LabelPosition::InsideEnd | LabelPosition::InsideBase) => true,
        Some(LabelPosition::OutsideEnd) => false,
        _ => at.stacked,
    };
    if inside {
        let room = ((hi - lo) / 2.0 - LABEL_SIZE * 0.8).max(0.0) * if at.end >= at.base { 1.0 } else { -1.0 };
        let shift = match at.place {
            Some(LabelPosition::InsideEnd) if !at.horizontal => room,
            Some(LabelPosition::InsideBase) if !at.horizontal => -room,
            _ => 0.0,
        };
        let mid = (lo + hi) / 2.0 + shift;
        let (x, y) = if at.horizontal { (mid, at.across) } else { (at.across, mid) };
        draw_label(ctx, x, y, text, on(at.fill), (HAlign::Center, VAlign::Middle));
        return;
    }
    let (x, y, align) = match (at.horizontal, v >= 0.0) {
        (true, true) => (hi + 3.0, at.across, (HAlign::Left, VAlign::Middle)),
        (true, false) => (lo - 3.0, at.across, (HAlign::Right, VAlign::Middle)),
        (false, true) => (at.across, lo - 2.0, (HAlign::Center, VAlign::Bottom)),
        (false, false) => (at.across, hi + 2.0, (HAlign::Center, VAlign::Top)),
    };
    draw_label(ctx, x, y, text, TEXT, align);
}

/// The values beside a line's points, for those inside the plot.
fn line_labels(ctx: &mut Ctx, s: &SeriesData, pts: &[Option<[f32; 2]>], plot: Bx, text: &dyn Fn(usize, f64) -> String) {
    let (dx, dy, align) = beside_point(s.labels.position);
    for (j, p) in pts.iter().enumerate() {
        if let (Some(p), Some(v)) = (p.filter(|p| inside(plot, *p)), s.values.get(j).copied().flatten()) {
            draw_label(ctx, p[0] + dx, p[1] + dy, &text(j, v), TEXT, align);
        }
    }
}

/// Renders Cartesian column, bar, line, area, and combination charts.
///
/// Resolves series families and their axes, calculates stacking and
/// category positions, and draws the corresponding primitives.
/// Explicit chart style 9 adds white outlines to column and bar
/// rectangles, including stacked and 100%-stacked variants.
pub(super) fn cartesian(ctx: &mut Ctx, chart: &Chart, data: &ChartData, area: Bx, horizontal: bool) {
    let ncat = data.categories.len().max(data.series.iter().map(|s| s.values.len()).max().unwrap_or(0)).min(MAX_CATS);
    if ncat == 0 {
        return;
    }
    let kinds: Vec<ChartKind> = data.series.iter().map(|s| if horizontal { chart.kind } else { s.kind }).collect();
    let fams: Vec<Fam> = kinds.iter().map(|k| family(*k)).collect();
    let any_primary = data.series.iter().any(|s| !s.secondary);
    let sec: Vec<bool> = data.series.iter().map(|s| s.secondary && any_primary && !horizontal).collect();

    let spans = series_spans(data, &fams, &sec, ncat);

    let axes = axis_scales(data, &fams, &sec, &spans, &chart.axes);
    let Some((s1, f1)) = axes.first() else { return };
    let y1 = ValAxis { scale: *s1, fmt: f1 };
    let y2 = axes.get(1).map(|(s, f)| ValAxis { scale: *s, fmt: f });
    // A forward forecast on a category axis adds empty category slots after the data.
    let fwd = data
        .series
        .iter()
        .enumerate()
        .filter(|(i, _)| kinds.get(*i).is_some_and(|k| supports_trendline(*k)))
        .map(|(_, s)| max_forward(s))
        .fold(0.0, f64::max);
    let ncat_slots = ncat.saturating_add(fwd.min(max_forward_slots(ncat)).ceil() as usize).min(MAX_CATS.max(ncat));
    let labels: Vec<String> = (0..ncat_slots).map(|j| if j < ncat { cat_label(data, j) } else { String::new() }).collect();
    // Outer levels padded to the slots (forecast slots stay in the last group).
    let outer: Vec<Vec<String>> =
        data.category_levels.iter().map(|l| (0..ncat_slots).map(|j| l.get(j).cloned().unwrap_or_default()).collect()).collect();
    let (area, table) = super::table::reserve(ctx, chart, data, area, ncat_slots);
    // Categories in reverse order; a data table and grouped categories keep theirs.
    let reversed = chart.axes.x.reversed && table.is_none() && outer.is_empty();
    let labels: Vec<String> = if reversed { labels.into_iter().rev().collect() } else { labels };
    let category_axis = super::table::category_axis(&table, &labels, &outer);
    let plot = frame(ctx, area, category_axis, &y1, y2.as_ref(), horizontal, chart.gridlines);
    if !plot.ok() {
        return;
    }
    let scale_of = |i: usize| -> Scale { if sec.get(i).copied().unwrap_or(false) { y2.as_ref().map(|a| a.scale).unwrap_or(*s1) } else { *s1 } };
    let cat_len = if horizontal { plot.h } else { plot.w };
    let cw = cat_len / ncat_slots as f32;
    let center = |j: usize| {
        let along = if reversed { ncat_slots.saturating_sub(j + 1) } else { j } as f32 + 0.5;
        if horizontal { plot.bottom() - along * cw } else { plot.x + along * cw }
    };
    // Bars and areas stop at the edge of the plot; lines are cut there (`draw_series_line`).
    let vpos = |v: f64, sc: &Scale| {
        let f = sc.frac(v).clamp(0.0, 1.0);
        if horizontal { plot.x + f * plot.w } else { plot.bottom() - f * plot.h }
    };

    let (slot_of, nslots) = column_slots(&fams, &sec);
    let bw = cw / (nslots + 1.5);
    let labels_on = chart.data_labels && ncat <= MAX_LABELS;
    // Area labels wait until every area is filled, so a later (stacked) area can't paint over them.
    let mut area_labels = Vec::new();

    // Areas first, then columns, then lines on top.
    for pass in 0..3 {
        for (i, s) in data.series.iter().enumerate() {
            let fam = fams.get(i).copied().unwrap_or(Fam::Col);
            let want = match pass {
                0 => matches!(fam, Fam::Area | Fam::AreaStack | Fam::Area100),
                1 => is_col(fam),
                _ => is_line(fam),
            };
            if !want {
                continue;
            }
            let sc = scale_of(i);
            let label = Labeler::new(s, false);
            let labels_on = labels_on && label.on();
            let row = match spans.get(i) {
                Some(r) => r,
                None => continue,
            };
            match pass {
                0 => {
                    let mut top = Vec::with_capacity(ncat * 2);
                    let mut base = Vec::with_capacity(ncat);
                    for (j, sp) in row.iter().enumerate() {
                        let (b, t) = sp.unwrap_or((0.0, 0.0));
                        let c = center(j);
                        top.push([c, vpos(t, &sc)]);
                        base.push([c, vpos(b, &sc)]);
                        // Source values (not stack totals), just above the top edge like the line labels.
                        if labels_on
                            && sp.is_some()
                            && let Some(v) = s.values.get(j).copied().flatten()
                        {
                            area_labels.push((c, vpos(t, &sc) - 5.0, label.text(&cat_label(data, j), v, None)));
                        }
                    }
                    if top.len() == 1 {
                        // A single point: give it some width.
                        if let (Some(t), Some(b)) = (top.first().copied(), base.first().copied()) {
                            top = vec![[t[0] - cw * 0.3, t[1]], [t[0] + cw * 0.3, t[1]]];
                            base = vec![[b[0] - cw * 0.3, b[1]], [b[0] + cw * 0.3, b[1]]];
                        }
                    }
                    let poly = decimate_area(top, base, MAX_LINE_PTS * 2);
                    if poly.len() >= 3 {
                        ctx.out.push(Prim::Polygon { pts: poly, fill: s.color, stroke: None });
                    }
                }
                1 => {
                    let k = slot_of.get(i).copied().unwrap_or(0) as f32;
                    // Hairline bars are merged per pixel column (their envelope is what shows).
                    let cull = merge_hairlines(bw, labels_on);
                    let stroke = (chart.style == 9).then_some((WHITE, 1.0));
                    let mut sink = BarSink::new(bw, horizontal, s.color, stroke, nslots, k);
                    for (j, sp) in row.iter().enumerate() {
                        let Some((b, t)) = sp else { continue };
                        let (pb, pt) = (vpos(*b, &sc), vpos(*t, &sc));
                        let c = center(j);
                        let lo = pb.min(pt);
                        let len = (pb - pt).abs();
                        sink.own = s.point(j).and_then(|p| p.color);
                        let fill = sink.own.unwrap_or(s.color);
                        sink.bar(ctx, cull, c, lo, len);
                        if labels_on && let Some(v) = s.values.get(j).copied().flatten() {
                            let t = label.text(&cat_label(data, j), v, None);
                            let across = (k + 0.5) * bw - nslots * bw / 2.0;
                            let across = if horizontal { c - across } else { c + across };
                            bar_label(
                                ctx,
                                &BarLabel { place: s.labels.position, stacked: fam != Fam::Col, horizontal, base: pb, end: pt, across, fill },
                                v,
                                &t,
                            );
                        }
                    }
                    sink.finish(ctx);
                }
                _ => {
                    let pts: Vec<Option<[f32; 2]>> =
                        row.iter().enumerate().map(|(j, sp)| sp.map(|(_, t)| [center(j), plot.bottom() - sc.frac_far(t) * plot.h])).collect();
                    draw_series_line(ctx, s, &pts, line_style_width(chart.style), plot);
                    let k = kinds.get(i).copied().unwrap_or(ChartKind::Line);
                    if has_markers(k) && cw >= 3.0 {
                        draw_markers(ctx, pts.iter().flatten().copied().filter(|p| inside(plot, *p)), 3.5, s.color);
                        draw_point_markers(ctx, s, &pts, plot);
                    }
                    if labels_on {
                        line_labels(ctx, s, &pts, plot, &|j, v| label.text(&cat_label(data, j), v, None));
                    }
                }
            }
        }
        for (x, y, t) in area_labels.drain(..) {
            draw_label(ctx, x, y, &t, TEXT, (HAlign::Center, VAlign::Bottom));
        }
    }
    for (i, s) in data.series.iter().enumerate() {
        let (Some(row), Some(fam)) = (spans.get(i), fams.get(i)) else { continue };
        // Shares of 100% have no length to add an amount to.
        if is_100(*fam) {
            continue;
        }
        let sc = scale_of(i);
        let k = slot_of.get(i).copied().unwrap_or(0) as f32;
        let aside = if is_col(*fam) { (k + 0.5) * bw - nslots * bw / 2.0 } else { 0.0 };
        let at = |j: usize| {
            let (_, t) = row.get(j).copied().flatten()?;
            let c = if horizontal { center(j) - aside } else { center(j) + aside };
            Some(if horizontal { [vpos(t, &sc), c] } else { [c, vpos(t, &sc)] })
        };
        for e in s.error_bars.iter().filter(|e| !e.horizontal) {
            draw_error_bars(ctx, e, plot, &sc, horizontal, &at, &|j| stack_shift(s, row, j));
        }
    }
    // Trendlines on top: x is the category number 1..n.
    let mut trend_labels = Vec::new();
    for (i, s) in data.series.iter().enumerate() {
        if s.trendlines.is_empty() || !kinds.get(i).is_some_and(|k| supports_trendline(*k)) {
            continue;
        }
        let sc = scale_of(i);
        let pts: Vec<(f64, f64)> = s.values.iter().take(ncat).enumerate().filter_map(|(j, v)| v.map(|v| ((j + 1) as f64, v))).collect();
        let frac = |x: f64, y: f64| {
            let fx = (x - 0.5) / ncat_slots as f64;
            (if reversed { 1.0 - fx } else { fx }, sc.pos(y))
        };
        let px = |(fx, fy): (f64, f64)| {
            if horizontal {
                [plot.x + fy as f32 * plot.w, plot.bottom() - fx as f32 * plot.h]
            } else {
                [plot.x + fx as f32 * plot.w, plot.bottom() - fy as f32 * plot.h]
            }
        };
        draw_trendlines(ctx, s, &pts, &frac, &px, &mut trend_labels, (0.5, ncat_slots as f64 + 0.5));
    }
    draw_trend_labels(ctx, plot, &trend_labels);
    super::table::draw(ctx, chart, data, plot, table.as_ref());
}

// ---------------------------------------------------------------- scatter & bubble

pub(super) fn scatter(ctx: &mut Ctx, chart: &Chart, data: &ChartData, area: Bx) {
    let pts_of = |s: &SeriesData| -> Vec<Option<(f64, f64)>> {
        s.values
            .iter()
            .enumerate()
            .map(|(j, v)| {
                let x = match &s.x {
                    Some(xs) => xs.get(j).copied().flatten(),
                    None => Some((j + 1) as f64),
                };
                match (x, v) {
                    (Some(x), Some(y)) => Some((x, *y)),
                    _ => None,
                }
            })
            .collect()
    };
    let all: Vec<Vec<Option<(f64, f64)>>> = data.series.iter().map(pts_of).collect();
    let Some((mut xlo, mut xhi)) = value_range(all.iter().flatten().flatten().map(|p| p.0)) else { return };
    // Forecasts extend the x axis to the trendline's ends.
    for (s, pts) in data.series.iter().zip(&all) {
        if let Some((lo, hi)) = value_range(pts.iter().flatten().map(|p| p.0)).filter(|_| !s.trendlines.is_empty()) {
            xlo = xlo.min(lo - max_backward(s));
            xhi = xhi.max(hi + max_forward(s));
        }
    }
    let Some((mut ylo, mut yhi)) = value_range(all.iter().flatten().flatten().map(|p| p.1)) else { return };
    for e in data.series.iter().flat_map(|s| &s.error_bars) {
        if let Some((lo, hi)) = value_range(e.low.iter().chain(&e.high).flatten().copied()) {
            let (a, b) = if e.horizontal { (&mut xlo, &mut xhi) } else { (&mut ylo, &mut yhi) };
            (*a, *b) = (a.min(lo), b.max(hi));
        }
    }
    let lowest = |of: fn(&(f64, f64)) -> f64| all.iter().flatten().flatten().map(of).filter(|v| *v > 0.0).reduce(f64::min);
    let (xf, yf) = (&chart.axes.x, &chart.axes.y);
    let xs = axis_scale(xlo, xhi, false, lowest(|p| p.0), xf);
    let ys = axis_scale(ylo, yhi, false, lowest(|p| p.1), yf);
    let fx = Fmt::new(xf.number_format.as_deref().unwrap_or("General"));
    let source = data.series.first().map(|s| s.number_format.as_str()).unwrap_or("General");
    let fy = Fmt::new(yf.number_format.as_deref().unwrap_or(source));
    let plot = frame(ctx, area, CatAxis::Numeric(xs, &fx), &ValAxis { scale: ys, fmt: &fy }, None, false, chart.gridlines);
    if !plot.ok() {
        return;
    }
    let map = |(x, y): (f64, f64)| [plot.x + xs.frac_far(x) * plot.w, plot.bottom() - ys.frac_far(y) * plot.h];
    let bubble = chart.kind == ChartKind::Bubble;
    let rmax = plot.w.min(plot.h) * 0.12;
    for (s, pts) in data.series.iter().zip(&all) {
        let px: Vec<Option<[f32; 2]>> = pts.iter().map(|p| p.map(map)).collect();
        if bubble {
            let sizes = s.sizes.as_deref().unwrap_or(&[]);
            let smax = sizes.iter().flatten().fold(0.0f64, |a, b| a.max(*b));
            let mut bubbles: Vec<([f32; 2], f64)> = px
                .iter()
                .enumerate()
                .filter_map(|(j, p)| {
                    let sz = if sizes.is_empty() { Some(1.0) } else { sizes.get(j).copied().flatten() };
                    match (p, sz) {
                        (Some(p), Some(sz)) if sz > 0.0 && inside(plot, *p) => Some((*p, sz)),
                        _ => None,
                    }
                })
                .take(MAX_MARKERS)
                .collect();
            bubbles.sort_by(|a, b| b.1.total_cmp(&a.1));
            let smax = if sizes.is_empty() { 1.0 } else { smax };
            let fill = [s.color[0], s.color[1], s.color[2], 0xC0];
            for (p, sz) in bubbles {
                let r = ((sz / smax).sqrt() as f32 * rmax).max(1.0);
                ctx.out.push(Prim::Circle { cx: p[0], cy: p[1], r, fill: Some(fill), stroke: Some((WHITE, 0.75)) });
            }
        } else {
            let lines = s.kind == ChartKind::ScatterLines;
            if lines {
                draw_series_line(ctx, s, &px, 2.0, plot);
            }
            if !lines || px.len() <= 500 {
                draw_markers(ctx, px.iter().flatten().copied().filter(|p| inside(plot, *p)), 3.5, s.color);
                draw_point_markers(ctx, s, &px, plot);
            }
        }
        for e in &s.error_bars {
            let scale = if e.horizontal { &xs } else { &ys };
            draw_error_bars(ctx, e, plot, scale, e.horizontal, &|j| px.get(j).copied().flatten(), &|_| 0.0);
        }
        let label = Labeler::new(s, false);
        if chart.data_labels && label.on() && pts.len() <= MAX_LABELS {
            let (dx, dy, align) = beside_point(s.labels.position);
            for (p, raw) in px.iter().zip(pts) {
                if let (Some(p), Some((x, y))) = (p.filter(|p| inside(plot, *p)), raw) {
                    draw_label(
                        ctx,
                        p[0] + dx,
                        p[1] + dy - if dy < 0.0 { 1.0 } else { 0.0 },
                        &label.text(&fx.format(*x, None), *y, None),
                        TEXT,
                        align,
                    );
                }
            }
        }
    }
    let mut trend_labels = Vec::new();
    for (s, pts) in data.series.iter().zip(&all) {
        if s.trendlines.is_empty() {
            continue;
        }
        let pts: Vec<(f64, f64)> = pts.iter().flatten().copied().collect();
        let frac = |x: f64, y: f64| (xs.pos(x), ys.pos(y));
        let px = |(fx, fy): (f64, f64)| [plot.x + fx as f32 * plot.w, plot.bottom() - fy as f32 * plot.h];
        draw_trendlines(ctx, s, &pts, &frac, &px, &mut trend_labels, (xs.min, xs.max));
    }
    draw_trend_labels(ctx, plot, &trend_labels);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_series_get_no_span_entries() {
        let empty = SeriesData::default();
        let full = SeriesData { values: vec![Some(1.0); 3], ..SeriesData::default() };
        let data = ChartData { series: vec![empty.clone(), full, empty], ..ChartData::default() };
        let fams = [Fam::Col; 3];
        let spans = series_spans(&data, &fams, &[false; 3], MAX_CATS);
        assert_eq!(spans.iter().map(Vec::len).collect::<Vec<_>>(), [0, MAX_CATS, 0]);
    }
}
