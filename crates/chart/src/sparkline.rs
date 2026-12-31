//! In-cell sparklines.

use gridcraft_model::SparklineKind;

use crate::render::{DOWN, finalize};
use crate::resolve::MAX_POINTS;
use crate::{Prim, Rgba};

/// The red negative columns take unless the sparkline says otherwise.
pub const SPARKLINE_DOWN: Rgba = DOWN;

/// What to draw: the points and the colours of the ones that stand out (`None`: like the rest).
#[derive(Clone, Debug, PartialEq)]
pub struct SparklineSpec {
    pub kind: SparklineKind,
    pub values: Vec<Option<f64>>,
    /// One date per value places the points along a date axis.
    pub dates: Option<Vec<Option<f64>>>,
    pub color: Rgba,
    /// Line thickness.
    pub width: f32,
    pub markers: Option<Rgba>,
    pub high: Option<Rgba>,
    pub low: Option<Rgba>,
    pub first: Option<Rgba>,
    pub last: Option<Rgba>,
    pub negative: Option<Rgba>,
    /// A line at zero, when zero is in view.
    pub axis: Option<Rgba>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Join the points on either side of a gap.
    pub span_gaps: bool,
    pub right_to_left: bool,
}

impl SparklineSpec {
    pub fn plain(kind: SparklineKind, values: Vec<Option<f64>>, color: Rgba, markers: bool) -> Self {
        SparklineSpec {
            kind,
            values,
            dates: None,
            color,
            width: 1.25,
            markers: markers.then_some(color),
            high: None,
            low: None,
            first: None,
            last: None,
            negative: None,
            axis: None,
            min: None,
            max: None,
            span_gaps: false,
            right_to_left: false,
        }
    }

    /// The colour of point `j` when it stands out from the others.
    fn accent(&self, j: usize, v: f64, (lo, hi): (f64, f64), (first, last): (usize, usize)) -> Option<Rgba> {
        let when = |on: bool, c: Option<Rgba>| c.filter(|_| on);
        when(v == hi, self.high)
            .or(when(v == lo, self.low))
            .or(when(j == first, self.first))
            .or(when(j == last, self.last))
            .or(when(v < 0.0, self.negative))
    }
}

/// Where each point stands between 0 and 1 along a date axis, with the width of one day (at
/// least one part in `n` when dates repeat). `None` without two different dates.
fn date_places(dates: &[Option<f64>], n: usize) -> Option<(Vec<Option<f32>>, f32)> {
    let known = || dates.iter().take(n).flatten().copied().filter(|d| d.is_finite());
    let (lo, hi) = known().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), d| (a.min(d), b.max(d)));
    if hi <= lo || !(hi - lo).is_finite() {
        return None;
    }
    let mut sorted: Vec<f64> = known().collect();
    sorted.sort_by(f64::total_cmp);
    let step = sorted.windows(2).filter_map(|w| Some(w.get(1)? - w.first()?)).filter(|d| *d > 0.0).fold(f64::INFINITY, f64::min);
    let places = (0..n).map(|j| dates.get(j).copied().flatten().filter(|d| d.is_finite()).map(|d| ((d - lo) / (hi - lo)) as f32)).collect();
    Some((places, (step / (hi - lo)) as f32))
}

/// Draws a sparkline into a `w`×`h` box at the origin. Gaps (`None`) break lines; column and
/// win/loss sparklines draw negatives in our "down" red.
pub fn render_sparkline(kind: SparklineKind, values: &[Option<f64>], color: Rgba, markers: bool, w: f32, h: f32) -> Vec<Prim> {
    let mut spec = SparklineSpec::plain(kind, values.iter().take(MAX_POINTS).copied().collect(), color, markers);
    spec.negative = (kind != SparklineKind::Line).then_some(DOWN);
    render_sparkline_spec(&spec, w, h)
}

/// Draws a sparkline with all its settings into a `w`×`h` box at the origin.
pub fn render_sparkline_spec(spec: &SparklineSpec, w: f32, h: f32) -> Vec<Prim> {
    let (kind, color) = (spec.kind, spec.color);
    if !(w.is_finite() && h.is_finite()) || w < 1.0 || h < 1.0 || w > 1e6 || h > 1e6 {
        return vec![];
    }
    let mut vals: Vec<Option<f64>> =
        spec.values.iter().take(MAX_POINTS).map(|v| v.filter(|x| x.is_finite()).map(|x| x.clamp(-1e300, 1e300))).collect();
    let n = vals.len();
    if n == 0 {
        return vec![];
    }
    let pad = (h * 0.1).clamp(0.5, 2.0);
    let (x0, y0, iw, ih) = (pad, pad, (w - 2.0 * pad).max(0.5), (h - 2.0 * pad).max(0.5));
    let mut out = Vec::new();
    let places = spec.dates.as_ref().and_then(|d| date_places(d, n));
    if let Some((places, _)) = &places {
        // A point without a date has no place on the axis.
        vals.iter_mut().zip(places).filter(|(_, at)| at.is_none()).for_each(|(v, _)| *v = None);
    }
    let (lo, hi) = vals.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    if !lo.is_finite() {
        return out;
    }
    // Points in the order they are drawn: along the date axis when there is one.
    let mut order: Vec<usize> = (0..n).collect();
    let place = |j: usize| places.as_ref().and_then(|(p, _)| p.get(j).copied().flatten());
    if places.is_some() {
        order.sort_by(|a, b| place(*a).unwrap_or(0.0).total_cmp(&place(*b).unwrap_or(0.0)));
        order.retain(|j| place(*j).is_some());
    }
    let value = |j: usize| vals.get(j).copied().flatten();
    let shown = || order.iter().copied().filter(|j| value(*j).is_some());
    let ends = (shown().next().unwrap_or(0), shown().next_back().unwrap_or(0));
    let flip = |x: f32| if spec.right_to_left { w - x } else { x };
    let win = kind == SparklineKind::WinLoss;
    // The values at the bottom and top edges.
    let (bottom, top) = match kind {
        SparklineKind::WinLoss => (-1.0, 1.0),
        SparklineKind::Column => (spec.min.unwrap_or(lo.min(0.0)), spec.max.unwrap_or(hi.max(0.0))),
        SparklineKind::Line => (spec.min.unwrap_or(lo), spec.max.unwrap_or(hi)),
    };
    let level = if kind == SparklineKind::Line { 0.5 } else { 0.0 };
    let fy = |v: f64| {
        let f = if top > bottom { ((v - bottom) / (top - bottom)).clamp(0.0, 1.0) as f32 } else { level };
        y0 + ih - f * ih
    };
    if let Some(axis) = spec.axis.filter(|_| bottom <= 0.0 && top >= 0.0 && top > bottom) {
        out.push(Prim::Line { pts: vec![[x0, fy(0.0)], [x0 + iw, fy(0.0)]], color: axis, width: 1.0, dash: false });
    }
    match kind {
        SparklineKind::Line => {
            let fx = |j: usize| {
                flip(match place(j) {
                    Some(at) => x0 + at * iw,
                    None if n > 1 => x0 + j as f32 / (n - 1) as f32 * iw,
                    None => x0 + iw / 2.0,
                })
            };
            let mut run: Vec<[f32; 2]> = Vec::new();
            let flush = |run: &mut Vec<[f32; 2]>, out: &mut Vec<Prim>| {
                if run.len() >= 2 {
                    let pts = if run.len() > 4000 { run.iter().step_by(run.len() / 2000 + 1).copied().collect() } else { std::mem::take(run) };
                    out.push(Prim::Line { pts, color, width: spec.width, dash: false });
                }
                run.clear();
            };
            for &j in &order {
                match value(j) {
                    Some(v) => run.push([fx(j), fy(v)]),
                    None if spec.span_gaps => {}
                    None => flush(&mut run, &mut out),
                }
            }
            flush(&mut run, &mut out);
            let r = (h * 0.08).clamp(1.0, 3.0).max(spec.width * 0.9);
            let step = (n / 500).max(1);
            let every = spec.markers.or_else(|| (n == 1).then_some(color));
            for (i, &j) in order.iter().enumerate() {
                let Some(v) = value(j) else { continue };
                let plain = every.filter(|_| i.is_multiple_of(step));
                if let Some(fill) = spec.accent(j, v, (lo, hi), ends).or(plain) {
                    out.push(Prim::Circle { cx: fx(j), cy: fy(v), r, fill: Some(fill), stroke: None });
                }
            }
        }
        SparklineKind::Column | SparklineKind::WinLoss => {
            // On a date axis a column is one step wide; the first and last keep half a step's room.
            let slot = places.as_ref().map_or(iw / n as f32, |(_, step)| iw * step / (1.0 + step));
            let bw = (slot * 0.8).max(0.25);
            let base = fy(0.0_f64.clamp(bottom.min(top), top.max(bottom)));
            for &j in &order {
                let Some(raw) = value(j) else { continue };
                let v = if win { raw.signum() * (raw != 0.0) as i32 as f64 } else { raw };
                if v == 0.0 && win {
                    continue;
                }
                let edge = fy(v);
                let (y, hh) = (edge.min(base), (edge - base).abs().max(0.5));
                let fill = spec.accent(j, raw, (lo, hi), ends).unwrap_or(color);
                let left = place(j).map_or(j as f32 * slot, |at| at * (iw - slot));
                let x = x0 + left + (slot - bw) / 2.0;
                let x = if spec.right_to_left { w - x - bw } else { x };
                out.push(Prim::Rect { x, y, w: bw, h: hh, fill: Some(fill), stroke: None, radius: 0.0 });
            }
        }
    }
    finalize(out, w, h)
}
