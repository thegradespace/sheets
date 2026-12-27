//! Series formatting: label text, error bars, single-point colours, and lines cut at the edge of
//! a plot whose axis stops short of the data.

use gridcraft_model::{DataLabels, LabelPosition};

use super::frame::Bx;
use super::lines::draw_runs;
use super::trend::clip_unit;
use super::{Ctx, Fmt, HAlign, LABEL_SIZE, Prim, Rgba, Scale, SeriesData, VAlign, WHITE};
use crate::ErrorBarData;

/// Most error bars drawn for one series: past this they are a solid block.
const MAX_ERROR_BARS: usize = 2000;

/// The words of a series' data labels, with their number formats prepared once.
pub(super) struct Labeler<'a> {
    spec: &'a DataLabels,
    series: &'a str,
    value: Fmt,
    percent: Fmt,
    separator: &'a str,
}

impl<'a> Labeler<'a> {
    /// `round`: a pie or doughnut, whose points have a share of the whole.
    pub(super) fn new(s: &'a SeriesData, round: bool) -> Self {
        let spec = &s.labels;
        let own = spec.number_format.as_deref();
        // One format serves the label: a percentage format is the share's, any other the value's.
        let share = own.filter(|f| round && spec.percent && f.contains('%'));
        Labeler {
            spec,
            series: &s.name,
            value: Fmt::new(own.filter(|_| share.is_none()).unwrap_or(&s.number_format)),
            percent: Fmt::new(share.unwrap_or("0%")),
            // Excel stacks a pie's category over its percentage when the file names no separator.
            separator: spec.separator.as_deref().unwrap_or(if round && spec.category && spec.percent { "\n" } else { ", " }),
        }
    }
    pub(super) fn on(&self) -> bool {
        self.spec.any()
    }
    /// The label of a point: its category, value and, in a pie, its share of the total.
    pub(super) fn text(&self, category: &str, v: f64, share: Option<f64>) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.spec.series_name {
            parts.push(self.series.to_string());
        }
        if self.spec.category {
            parts.push(category.to_string());
        }
        if self.spec.value {
            parts.push(self.value.format(v, None));
        }
        if let Some(p) = share.filter(|_| self.spec.percent) {
            parts.push(self.percent.format(p, None));
        }
        parts.retain(|p| !p.is_empty());
        parts.join(self.separator)
    }
}

/// Width of a label that may have several lines, and its height.
pub(super) fn label_size(ctx: &Ctx, t: &str) -> (f32, f32) {
    let w = t.split('\n').map(|l| ctx.tw(l, LABEL_SIZE)).fold(0.0, f32::max);
    (w, t.split('\n').count() as f32 * LABEL_SIZE * 1.2)
}

/// Draws a label, one line of text under another.
pub(super) fn draw_label(ctx: &mut Ctx, x: f32, y: f32, t: &str, color: Rgba, (h, v): (HAlign, VAlign)) {
    if !t.contains('\n') {
        ctx.text(x, y, t, LABEL_SIZE, color, (h, v));
        return;
    }
    let lines: Vec<&str> = t.split('\n').take(4).collect();
    let step = LABEL_SIZE * 1.2;
    let rest = lines.len().saturating_sub(1) as f32 * step;
    let first = match v {
        VAlign::Top => y,
        VAlign::Middle => y - rest / 2.0,
        VAlign::Bottom => y - rest,
    };
    for (i, l) in lines.into_iter().enumerate() {
        ctx.text(x, first + i as f32 * step, l, LABEL_SIZE, color, (h, v));
    }
}

/// Where a line's or a scatter's label goes: offset from the point, and its alignment.
pub(super) fn beside_point(p: Option<LabelPosition>) -> (f32, f32, (HAlign, VAlign)) {
    match p {
        Some(LabelPosition::Below) => (0.0, 5.0, (HAlign::Center, VAlign::Top)),
        Some(LabelPosition::Left) => (-6.0, 0.0, (HAlign::Right, VAlign::Middle)),
        Some(LabelPosition::Right) => (6.0, 0.0, (HAlign::Left, VAlign::Middle)),
        Some(LabelPosition::Center) => (0.0, 0.0, (HAlign::Center, VAlign::Middle)),
        _ => (0.0, -5.0, (HAlign::Center, VAlign::Bottom)),
    }
}

/// Whether `p` lies in the plot, or on its edge.
pub(super) fn inside(plot: Bx, p: [f32; 2]) -> bool {
    let e = 0.5;
    p[0] >= plot.x - e && p[0] <= plot.right() + e && p[1] >= plot.y - e && p[1] <= plot.bottom() + e
}

/// The line through `pts` as seen in the plot: cut where it leaves, with a gap outside. Points
/// already inside come back untouched.
fn cut_to_plot(plot: Bx, pts: &[Option<[f32; 2]>]) -> Option<Vec<Option<[f32; 2]>>> {
    if pts.iter().flatten().all(|p| inside(plot, *p)) {
        return None;
    }
    let unit: Vec<Option<(f64, f64)>> =
        pts.iter().map(|p| p.map(|p| (f64::from((p[0] - plot.x) / plot.w), f64::from((p[1] - plot.y) / plot.h)))).collect();
    let mut out = Vec::with_capacity(pts.len());
    for run in clip_unit(&unit) {
        out.extend(run.into_iter().map(|(x, y)| Some([plot.x + x as f32 * plot.w, plot.y + y as f32 * plot.h])));
        out.push(None);
    }
    Some(out)
}

/// A series' line with its own width and dash.
pub(super) fn draw_series_line(ctx: &mut Ctx, s: &SeriesData, pts: &[Option<[f32; 2]>], width: f32, plot: Bx) {
    let cut = cut_to_plot(plot, pts);
    let from = ctx.out.len();
    let width = s.line_width.filter(|w| w.is_finite() && *w > 0.0).map_or(width, |w| w.clamp(0.25, 24.0));
    draw_runs(ctx, cut.as_deref().unwrap_or(pts), s.color, width, s.smooth.then_some(plot));
    if s.line_dashed {
        for p in ctx.out.iter_mut().skip(from) {
            if let Prim::Line { dash, .. } = p {
                *dash = true;
            }
        }
    }
}

/// Markers of points with a colour of their own, over the series' markers.
pub(super) fn draw_point_markers(ctx: &mut Ctx, s: &SeriesData, pts: &[Option<[f32; 2]>], plot: Bx) {
    for p in &s.points {
        if let (Some(color), Some(Some(at))) = (p.color, pts.get(p.index as usize))
            && inside(plot, *at)
        {
            ctx.out.push(Prim::Circle { cx: at[0], cy: at[1], r: 3.5, fill: Some(color), stroke: Some((WHITE, 0.75)) });
        }
    }
}

/// The error bars of a series whose point `j` is drawn at `at(j)`, along the axis `scale` that
/// runs across (`across`) or up the plot. `shift(j)` moves a bar with the stack it stands on.
pub(super) fn draw_error_bars(
    ctx: &mut Ctx,
    bars: &ErrorBarData,
    plot: Bx,
    scale: &Scale,
    across: bool,
    at: &dyn Fn(usize) -> Option<[f32; 2]>,
    shift: &dyn Fn(usize) -> f64,
) {
    let along = |v: f64| {
        let f = scale.frac(v).clamp(0.0, 1.0);
        if across { plot.x + f * plot.w } else { plot.bottom() - f * plot.h }
    };
    let width = bars.width.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(1.0).clamp(0.25, 12.0);
    for (j, (lo, hi)) in bars.low.iter().zip(&bars.high).enumerate().take(MAX_ERROR_BARS) {
        let (Some(lo), Some(hi), Some(p)) = (lo, hi, at(j)) else { continue };
        // A bar wholly off the plot, or beside a point that is, isn't drawn.
        let side = if across { p[1] >= plot.y && p[1] <= plot.bottom() } else { p[0] >= plot.x && p[0] <= plot.right() };
        let (lo, hi) = (lo + shift(j), hi + shift(j));
        let (flo, fhi) = (scale.frac(lo), scale.frac(hi));
        if !side || flo.max(fhi) < 0.0 || flo.min(fhi) > 1.0 {
            continue;
        }
        let (a, b) = (along(lo), along(hi));
        let mut line = |pts: [[f32; 2]; 2], dash: bool| ctx.out.push(Prim::Line { pts: pts.to_vec(), color: bars.color, width, dash });
        line(if across { [[a, p[1]], [b, p[1]]] } else { [[p[0], a], [p[0], b]] }, bars.dashed);
        for (end, frac, cap) in [(a, flo, bars.low_cap), (b, fhi, bars.high_cap)] {
            if cap && (0.0..=1.0).contains(&frac) {
                line(if across { [[end, p[1] - 3.0], [end, p[1] + 3.0]] } else { [[p[0] - 3.0, end], [p[0] + 3.0, end]] }, false);
            }
        }
    }
}
