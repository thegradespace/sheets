//! Value-axis scaling ("nice numbers") and label formatting.

use gridcraft_core::{DateSystem, Value, number_to_text};
use gridcraft_model::AxisFormat;
use gridcraft_numfmt::{NumberFormat, format_value};

/// Largest magnitude we plot; bigger values are clamped so ranges stay finite.
pub(crate) const MAX_ABS: f64 = 1e300;

/// An axis scale: `min..=max` with gridlines every `step`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scale {
    pub min: f64,
    pub max: f64,
    /// Distance between gridlines; on a logarithmic scale, the number of powers between them.
    pub step: f64,
    /// Base of a logarithmic scale. `min` and `max` are above 0 then.
    pub log: Option<f64>,
    /// `max` stands where `min` usually does.
    pub reversed: bool,
}

impl Scale {
    /// Tick values from `min` to `max` (at most 51).
    pub fn ticks(&self) -> Vec<f64> {
        let span = self.max - self.min;
        if !(span.is_finite() && self.step.is_finite() && self.step > 0.0 && span > 0.0) {
            return vec![self.min];
        }
        if let Some(b) = self.log {
            let first = self.min.log(b);
            let n = (((self.max.log(b) - first) / self.step + 1e-6).floor() as i64).clamp(0, 50);
            return (0..=n).map(|i| b.powf(first + i as f64 * self.step)).collect();
        }
        // Steps that fit: an axis whose maximum is set off the step grid ends between two.
        let n = ((span / self.step + 1e-6).floor() as i64).clamp(0, 50);
        (0..=n)
            .map(|i| {
                let v = self.min + i as f64 * self.step;
                // Snap away accumulated float error, but only onto a multiple of the step that is
                // really that close: a `min` off the step grid must keep its own ticks.
                let snapped = (v / self.step).round() * self.step;
                let v = if (snapped - v).abs() < self.step * 1e-9 { snapped } else { v };
                if v.abs() < self.step * 1e-9 { 0.0 } else { v }
            })
            .collect()
    }
    /// Position of `v` along the axis, 0 at `min`, 1 at `max` (clamped to a sane band).
    pub fn frac(&self, v: f64) -> f32 {
        self.pos(v).clamp(-0.5, 1.5) as f32
    }
    /// [`Scale::frac`] for a line's points, kept far enough out that the line leaves the plot at
    /// its true slope.
    pub(crate) fn frac_far(&self, v: f64) -> f32 {
        self.pos(v).clamp(-1e4, 1e4) as f32
    }
    /// Position of `v` along the axis, not clamped.
    pub(crate) fn pos(&self, v: f64) -> f64 {
        let span = self.max - self.min;
        if !(span.is_finite() && span > 0.0 && v.is_finite()) {
            return 0.0;
        }
        let f = match self.log {
            // A logarithmic axis has no place for zero or less: Excel stands them on its foot.
            Some(_) if v <= 0.0 => 0.0,
            Some(_) => (v / self.min).ln() / (self.max / self.min).ln(),
            None => (v - self.min) / span,
        };
        if self.reversed { 1.0 - f } else { f }
    }
    /// The step that fixes the decimals of the labels; none on a logarithmic scale, whose labels
    /// differ in size.
    pub(crate) fn label_step(&self) -> Option<f64> {
        self.log.is_none().then_some(self.step)
    }
}

/// The smallest step of 1, 2 or 5 × 10ⁿ with at most 8 intervals in `range`.
fn nice_step(range: f64) -> f64 {
    let e = (range / 8.0).log10().floor();
    let steps = [e, e + 1.0].into_iter().flat_map(|k| [1.0, 2.0, 5.0].map(|m| m * 10f64.powf(k)));
    steps.into_iter().find(|s| s.is_finite() && range / s <= 8.0 + 1e-9).unwrap_or(range)
}

/// The scale of an axis showing `lo..=hi`: automatic ([`nice_scale`]) but for what `f` sets.
/// `lowest` is the smallest value above 0, where a logarithmic scale starts.
pub(crate) fn axis_scale(lo: f64, hi: f64, force_zero: bool, lowest: Option<f64>, f: &AxisFormat) -> Scale {
    let set = |v: Option<f64>| v.filter(|v| v.is_finite()).map(clean);
    if let Some(s) = f.log_base.filter(|b| (2.0..=1000.0).contains(b)).and_then(|b| log_scale(b, hi, lowest, f)) {
        return s;
    }
    let (min, max) = match (set(f.min), set(f.max)) {
        // Limits the wrong way round show nothing: the axis stays automatic.
        (Some(a), Some(b)) if a >= b => (None, None),
        limits => limits,
    };
    let lo = min.unwrap_or(lo);
    let hi = max.unwrap_or(hi).max(lo);
    limited(nice_scale(lo, hi, force_zero), f)
}

/// Scale `auto` with the limits and step `f` sets.
pub(crate) fn limited(auto: Scale, f: &AxisFormat) -> Scale {
    let set = |v: Option<f64>| v.filter(|v| v.is_finite()).map(clean);
    let (min, max, major) = (set(f.min), set(f.max), set(f.major).filter(|s| *s > 0.0));
    let mut s = Scale { reversed: f.reversed, ..auto };
    if min.is_none() && max.is_none() && major.is_none() {
        return s;
    }
    (s.min, s.max) = (min.unwrap_or(auto.min), max.unwrap_or(auto.max));
    if s.max <= s.min {
        return Scale { reversed: f.reversed, ..auto };
    }
    s.step = major.unwrap_or_else(|| nice_step(s.max - s.min));
    // An end left automatic is a whole number of steps out.
    if min.is_none() {
        s.min = if max.is_some() || major.is_some() { (s.min / s.step + 1e-9).floor() * s.step } else { s.min };
    }
    if max.is_none() {
        s.max = s.min + ((s.max - s.min) / s.step - 1e-9).ceil().max(1.0) * s.step;
    }
    // A step far too small for the range would draw a solid block of gridlines.
    let n = (s.max - s.min) / s.step;
    if n > 50.0 {
        s.step *= (n / 50.0).ceil();
    }
    if s.max.is_finite() && s.min.is_finite() && s.step.is_finite() { s } else { Scale { reversed: f.reversed, ..auto } }
}

/// A logarithmic scale up to `hi`, or `None` when nothing is above 0.
fn log_scale(base: f64, hi: f64, lowest: Option<f64>, f: &AxisFormat) -> Option<Scale> {
    let set = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0).map(clean);
    let lowest = lowest.filter(|v| *v > 0.0 && hi > 0.0);
    // Excel's automatic axis starts at 1, or at the power below the data when that is smaller.
    let min = set(f.min).or_else(|| lowest.map(|v| if v >= 1.0 { 1.0 } else { base.powf((v.log(base) + 1e-9).floor()) }))?;
    let max = set(f.max).unwrap_or_else(|| base.powf((clean(hi).max(min).log(base) - 1e-9).ceil()));
    let max = if max > min { max } else { min * base };
    let powers = max.log(base) - min.log(base);
    (min > 0.0 && max.is_finite()).then_some(Scale { min, max, step: (powers / 12.0).ceil().max(1.0), log: Some(base), reversed: f.reversed })
}

pub(crate) fn clean(v: f64) -> f64 {
    if v.is_finite() { v.clamp(-MAX_ABS, MAX_ABS) } else { 0.0 }
}

/// Picks a "nice" scale (steps of 1, 2 or 5 × 10ⁿ, 4–9 gridlines) covering `lo..=hi`.
///
/// `force_zero` always includes 0 (columns, bars, areas). Otherwise 0 is still included when the
/// data sits reasonably close to it (min below 5/6 of max), like common spreadsheet behaviour.
/// A little headroom is added past the data so the extreme value doesn't touch the frame.
pub fn nice_scale(lo: f64, hi: f64, force_zero: bool) -> Scale {
    let (mut lo, mut hi) = (clean(lo), clean(hi));
    if lo > hi {
        std::mem::swap(&mut lo, &mut hi);
    }
    if force_zero || (lo > 0.0 && lo < hi * 5.0 / 6.0) || lo == hi {
        lo = lo.min(0.0);
    }
    if force_zero || (hi < 0.0 && hi > lo * 5.0 / 6.0) || lo == hi {
        hi = hi.max(0.0);
    }
    if lo == hi {
        // Both zero.
        return Scale { min: 0.0, max: 1.0, step: 0.2, ..Scale::default() };
    }
    let range = hi - lo;
    if hi > 0.0 {
        hi += range * 0.05;
    }
    if lo < 0.0 {
        lo -= range * 0.05;
    }
    let range = hi - lo;
    if !range.is_finite() || range <= 0.0 {
        return Scale { min: 0.0, max: 1.0, step: 0.2, ..Scale::default() };
    }
    let e = (range / 8.0).log10().floor();
    let mut chosen = None;
    'outer: for k in [e - 1.0, e, e + 1.0, e + 2.0] {
        let p = 10f64.powf(k);
        for m in [1.0, 2.0, 5.0] {
            let s = m * p;
            if !(s.is_finite() && s > 0.0) {
                continue;
            }
            let intervals = (hi / s - 1e-9).ceil() - (lo / s + 1e-9).floor();
            if intervals <= 8.0 {
                chosen = Some(s);
                break 'outer;
            }
        }
    }
    let step = chosen.unwrap_or(range);
    let mut min = (lo / step + 1e-9).floor() * step;
    let mut max = (hi / step - 1e-9).ceil() * step;
    if min.abs() < step * 1e-9 {
        min = 0.0;
    }
    if max.abs() < step * 1e-9 {
        max = 0.0;
    }
    if !(min.is_finite() && max.is_finite()) || max <= min {
        return Scale { min: lo, max: hi, step: range, ..Scale::default() };
    }
    Scale { min, max, step, ..Scale::default() }
}

/// A number format prepared once and reused for many labels.
pub(crate) struct Fmt {
    general: bool,
    fmt: NumberFormat,
}

impl Fmt {
    pub fn new(code: &str) -> Fmt {
        let t = code.trim();
        let general = t.is_empty() || t.eq_ignore_ascii_case("general");
        Fmt { general, fmt: NumberFormat::parse_cached(if general { "General" } else { t }) }
    }
    /// Formats `v`; `step` (axis labels) fixes the decimals for General.
    pub fn format(&self, v: f64, step: Option<f64>) -> String {
        let mut v = clean(v);
        if let Some(s) = step
            && s > 0.0
            && (v / s).abs() < 1e-9
        {
            v = 0.0;
        }
        if self.general {
            return general_text(v, step);
        }
        let mut t = format_value(&Value::Number(v), &self.fmt, DateSystem::D1900).text;
        if t.chars().count() > 40 {
            t = t.chars().take(40).collect();
        }
        t
    }
}

fn general_text(v: f64, step: Option<f64>) -> String {
    if v == 0.0 {
        return "0".into();
    }
    match step {
        Some(s) if s.is_finite() && s > 0.0 && v.abs() < 1e11 && v.abs() >= 1e-9 => {
            let d = (-s.log10().floor()).clamp(0.0, 10.0) as usize;
            let t = format!("{:.*}", d, v);
            if t.trim_start_matches('-').chars().all(|c| c == '0' || c == '.') { "0".into() } else { t }
        }
        _ => number_to_text(v),
    }
}

/// Formats a number with a format code (General shows up to the precision implied by `step`).
pub fn format_number(v: f64, code: &str, step: Option<f64>) -> String {
    Fmt::new(code).format(v, step)
}
