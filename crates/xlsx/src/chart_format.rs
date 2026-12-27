//! Chart settings beyond the data (`gridcraft_model::chart_format`): axis limits and steps, line
//! width and dash, single points, data labels and error bars, read from and written to a chart
//! part.

use std::fmt::Write as _;

use gridcraft_model::{AxisFormat, DataLabels, ErrorAmount, ErrorBarSides, ErrorBars, LabelPosition, LineDash, PointFormat, Series, Theme};

use crate::chart::{DASHES, EMU_PER_PT};
use crate::drawing::{dml_color, srgb};
use crate::xml::{El, esc, num};

/// Width of a line that sets none, in points.
const DEFAULT_LINE: f32 = 2.25;
/// Most points formatted on their own kept for one series.
const MAX_POINT_FORMATS: usize = 10_000;

// ---------------------------------------------------------------- reading

/// A number format of the chart's own (`c:numFmt` not linked to the cells).
fn own_format(e: &El) -> Option<String> {
    let f = e.child("numFmt").filter(|f| !f.flag("sourceLinked", false))?;
    f.attr("formatCode").map(str::trim).filter(|c| !c.is_empty()).map(str::to_string)
}

pub(crate) fn read_axis(a: Option<&El>) -> AxisFormat {
    let Some(a) = a else { return AxisFormat::default() };
    let scaling = |name: &str| a.child("scaling").and_then(|s| s.child(name)).and_then(|c| c.attr_f64("val"));
    let step = |name: &str| a.child(name).and_then(|c| c.attr_f64("val")).filter(|v| *v > 0.0);
    AxisFormat {
        min: scaling("min"),
        max: scaling("max"),
        major: step("majorUnit"),
        minor: step("minorUnit"),
        log_base: scaling("logBase").filter(|b| (2.0..=1000.0).contains(b)),
        reversed: a.child("scaling").and_then(|s| s.child_val("orientation")) == Some("maxMin"),
        number_format: own_format(a),
    }
}

/// Width in points and dash of an outline (`a:ln`).
fn read_line(ln: Option<&El>) -> (Option<f32>, Option<LineDash>) {
    let width = ln.and_then(|l| l.attr_f64("w")).map(|w| (w / EMU_PER_PT) as f32).filter(|w| w.is_finite() && *w > 0.0);
    let dash = ln.and_then(|l| l.child_val("prstDash")).and_then(|v| DASHES.iter().find(|(_, n)| *n == v)).map(|(d, _)| *d);
    (width, dash.filter(|d| *d != LineDash::Solid))
}

/// What a `c:dLbls` shows, or `None` when it says nothing (only labels of single points).
fn read_labels(d: &El) -> Option<DataLabels> {
    if d.child("delete").is_some_and(|c| c.flag("val", true)) {
        return Some(DataLabels::none());
    }
    let show = |name: &str| d.child(name).map(|c| c.flag("val", true));
    let flags = [show("showVal"), show("showPercent"), show("showCatName"), show("showSerName")];
    if flags.iter().all(Option::is_none) {
        return None;
    }
    let [value, percent, category, series_name] = flags.map(|f| f == Some(true));
    Some(DataLabels {
        value,
        percent,
        category,
        series_name,
        separator: d.child("separator").map(|s| s.text.clone()),
        number_format: own_format(d),
        position: d.child_val("dLblPos").and_then(LabelPosition::from_xml),
    })
}

fn read_error_bars(e: &El, reference: &mut dyn FnMut(&El) -> Option<String>) -> Option<ErrorBars> {
    let val = || e.child("val").and_then(|v| v.attr_f64("val"));
    let amount = match e.child_val("errValType")? {
        "fixedVal" => ErrorAmount::Fixed(val()?),
        "percentage" => ErrorAmount::Percentage(val()?),
        "stdDev" => ErrorAmount::StandardDeviation(val().unwrap_or(1.0)),
        "stdErr" => ErrorAmount::StandardError,
        "cust" => ErrorAmount::Custom { plus: e.child("plus").and_then(&mut *reference), minus: e.child("minus").and_then(&mut *reference) },
        _ => return None,
    };
    let ln = e.child("spPr").and_then(|s| s.child("ln"));
    let (width, dash) = read_line(ln);
    Some(ErrorBars {
        horizontal: e.child_val("errDir") == Some("x"),
        sides: match e.child_val("errBarType") {
            Some("plus") => ErrorBarSides::Plus,
            Some("minus") => ErrorBarSides::Minus,
            _ => ErrorBarSides::Both,
        },
        amount,
        no_end_cap: e.child("noEndCap").is_some_and(|c| c.flag("val", true)),
        color: ln.and_then(|l| l.child("solidFill")).and_then(dml_color),
        width,
        dash,
    })
}

/// Reads the formatting of series element `ser`, whose group's labels are `group_labels`, into
/// `s`. `line_like`: its outline is the line drawn (`c:spPr/a:ln`), not the edge of a bar.
/// `reference` reads a `c:plus` or `c:minus`.
pub(crate) fn read_series(s: &mut Series, ser: &El, group: Option<&El>, line_like: bool, reference: &mut dyn FnMut(&El) -> Option<String>) {
    if line_like {
        // A marker-only scatter hides its line; 2.25 points is a line's usual width.
        let ln = ser.path(&["spPr", "ln"]).filter(|l| l.child("noFill").is_none());
        (s.line_width, s.line_dash) = read_line(ln);
        s.line_width = s.line_width.filter(|w| *w != DEFAULT_LINE);
    }
    let labels = ser.child("dLbls").and_then(read_labels).or_else(|| group.and_then(|g| g.child("dLbls")).and_then(read_labels));
    s.labels = Some(labels.unwrap_or_else(DataLabels::none)).filter(|l| *l != DataLabels::default());
    s.error_bars = ser.kids("errBars").take(2).filter_map(|e| read_error_bars(e, reference)).collect();
    s.explosion = ser.child("explosion").and_then(|e| e.attr_u32("val")).unwrap_or(0).min(400);
    s.points = ser
        .kids("dPt")
        .take(MAX_POINT_FORMATS)
        .filter_map(|p| {
            // A point of a line is coloured by its marker, any other by its fill.
            let fill = p.path(&["spPr", "solidFill"]).or_else(|| p.path(&["marker", "spPr", "solidFill"]));
            let fill = fill.or_else(|| p.path(&["spPr", "ln", "solidFill"]).filter(|_| line_like));
            let point = PointFormat {
                index: p.child("idx")?.attr_u32("val")?,
                color: fill.and_then(dml_color),
                explosion: p.child("explosion").and_then(|e| e.attr_u32("val")).map(|e| e.min(400)),
            };
            (point.color.is_some() || point.explosion.is_some()).then_some(point)
        })
        .collect();
}

/// Settles the labels read into `series`: with none that says something, the chart shows no
/// labels and none of them keeps an "off" of its own.
pub(crate) fn settle_labels(series: &mut [Series], shown: bool) -> bool {
    let any = shown || series.iter().any(|s| s.labels.as_ref().is_some_and(DataLabels::any));
    if !any {
        for s in series {
            s.labels = None;
        }
    }
    any
}

// ---------------------------------------------------------------- writing

/// `c:scaling` of an axis, its children in the schema's order.
pub(crate) fn scaling_xml(f: &AxisFormat) -> String {
    let mut x = String::from("<c:scaling>");
    if let Some(b) = f.log_base.filter(|b| (2.0..=1000.0).contains(b)) {
        let _ = write!(x, "<c:logBase val=\"{}\"/>", num(b));
    }
    let _ = write!(x, "<c:orientation val=\"{}\"/>", if f.reversed { "maxMin" } else { "minMax" });
    for (tag, v) in [("max", f.max), ("min", f.min)] {
        if let Some(v) = v.filter(|v| v.is_finite()) {
            let _ = write!(x, "<c:{tag} val=\"{}\"/>", num(v));
        }
    }
    x.push_str("</c:scaling>");
    x
}

/// `c:majorUnit` and `c:minorUnit` of a value axis.
pub(crate) fn units_xml(f: &AxisFormat) -> String {
    let mut x = String::new();
    for (tag, v) in [("majorUnit", f.major), ("minorUnit", f.minor)] {
        if let Some(v) = v.filter(|v| v.is_finite() && *v > 0.0) {
            let _ = write!(x, "<c:{tag} val=\"{}\"/>", num(v));
        }
    }
    x
}

pub(crate) fn number_format_xml(code: Option<&str>) -> String {
    match code {
        Some(c) => format!("<c:numFmt formatCode=\"{}\" sourceLinked=\"0\"/>", esc(c)),
        None => "<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/>".into(),
    }
}

/// Width of a line in EMU (`ST_LineWidth`: 0 to 20,116,800).
pub(crate) fn emu(w: f32) -> i64 {
    (f64::from(w) * EMU_PER_PT).round().clamp(0.0, 20_116_800.0) as i64
}

pub(crate) fn dash_xml(d: Option<LineDash>) -> String {
    d.and_then(|d| DASHES.iter().find(|(k, _)| *k == d)).map(|(_, n)| format!("<a:prstDash val=\"{n}\"/>")).unwrap_or_default()
}

/// `a:ln` with what is set of its colour, width and dash.
fn line_xml(color: Option<String>, width: Option<f32>, dash: Option<LineDash>) -> String {
    let mut x = String::from("<a:ln");
    if let Some(w) = width.filter(|w| w.is_finite()) {
        let _ = write!(x, " w=\"{}\"", emu(w));
    }
    x.push('>');
    if let Some(c) = color {
        let _ = write!(x, "<a:solidFill>{c}</a:solidFill>");
    }
    x.push_str(&dash_xml(dash));
    x.push_str("</a:ln>");
    x
}

/// Which chart elements a series of a group may hold.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Columns, bars and bubbles.
    Filled,
    /// Lines, scatters and radars: a point is coloured by its marker.
    Marked,
    Slices,
    Area,
}

/// The `c:dPt`s of a series.
pub(crate) fn points_xml(s: &Series, shape: Shape, theme: &Theme) -> String {
    let mut x = String::new();
    if shape == Shape::Area {
        return x;
    }
    for p in s.points.iter().take(MAX_POINT_FORMATS) {
        let color = p.color.as_ref().and_then(|c| srgb(c, theme));
        let explosion = p.explosion.filter(|_| shape == Shape::Slices);
        if color.is_none() && explosion.is_none() {
            continue;
        }
        let _ = write!(x, "<c:dPt><c:idx val=\"{}\"/>", p.index);
        if shape == Shape::Filled {
            x.push_str("<c:invertIfNegative val=\"0\"/>");
        }
        if let (Shape::Marked, Some(c)) = (shape, &color) {
            let _ = write!(x, "<c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/><c:spPr><a:solidFill>{c}</a:solidFill></c:spPr></c:marker>");
        }
        x.push_str("<c:bubble3D val=\"0\"/>");
        if let Some(e) = explosion {
            let _ = write!(x, "<c:explosion val=\"{e}\"/>");
        }
        if let Some(c) = color.filter(|_| shape != Shape::Marked) {
            let _ = write!(x, "<c:spPr><a:solidFill>{c}</a:solidFill></c:spPr>");
        }
        x.push_str("</c:dPt>");
    }
    x
}

/// Positions Excel accepts for the labels of a group; any other makes it report the file damaged.
fn allowed(p: LabelPosition, group: &str) -> bool {
    use LabelPosition::*;
    match group {
        "clustered" => matches!(p, Center | InsideEnd | InsideBase | OutsideEnd),
        "stacked" => matches!(p, Center | InsideEnd | InsideBase),
        "point" => matches!(p, Center | Left | Right | Above | Below),
        "pie" => matches!(p, BestFit | Center | InsideEnd | OutsideEnd),
        _ => false,
    }
}

/// `c:dLbls` saying `l`. `group` names the positions its kind of chart allows.
pub(crate) fn labels_xml(l: &DataLabels, group: &str) -> String {
    let mut x = String::from("<c:dLbls>");
    if let Some(f) = &l.number_format {
        x.push_str(&number_format_xml(Some(f)));
    }
    if let Some(p) = l.position.filter(|p| allowed(*p, group)) {
        let _ = write!(x, "<c:dLblPos val=\"{}\"/>", p.xml());
    }
    let round = matches!(group, "pie" | "ring");
    let _ = write!(
        x,
        "<c:showLegendKey val=\"0\"/><c:showVal val=\"{}\"/><c:showCatName val=\"{}\"/><c:showSerName val=\"{}\"/><c:showPercent val=\"{}\"/><c:showBubbleSize val=\"0\"/>",
        l.value as u8,
        l.category as u8,
        l.series_name as u8,
        (l.percent && round) as u8
    );
    if let Some(s) = &l.separator {
        let _ = write!(x, "<c:separator>{}</c:separator>", esc(s));
    }
    x.push_str("</c:dLbls>");
    x
}

/// The `c:errBars` of a series. `data` writes a `c:plus` or `c:minus`; `both_ways`: a scatter or
/// bubble, whose bars name their direction.
pub(crate) fn error_bars_xml(s: &Series, both_ways: bool, theme: &Theme, data: &dyn Fn(&str, Option<&str>) -> String) -> String {
    let mut x = String::new();
    for e in s.error_bars.iter().take(2).filter(|e| both_ways || !e.horizontal) {
        x.push_str("<c:errBars>");
        if both_ways {
            let _ = write!(x, "<c:errDir val=\"{}\"/>", if e.horizontal { "x" } else { "y" });
        }
        let sides = match e.sides {
            ErrorBarSides::Both => "both",
            ErrorBarSides::Plus => "plus",
            ErrorBarSides::Minus => "minus",
        };
        let (kind, val) = match &e.amount {
            ErrorAmount::Fixed(v) => ("fixedVal", Some(*v)),
            ErrorAmount::Percentage(v) => ("percentage", Some(*v)),
            ErrorAmount::StandardDeviation(v) => ("stdDev", Some(*v)),
            ErrorAmount::StandardError => ("stdErr", None),
            ErrorAmount::Custom { .. } => ("cust", None),
        };
        let _ = write!(x, "<c:errBarType val=\"{sides}\"/><c:errValType val=\"{kind}\"/><c:noEndCap val=\"{}\"/>", e.no_end_cap as u8);
        if let ErrorAmount::Custom { plus, minus } = &e.amount {
            for (tag, f) in [("plus", plus), ("minus", minus)] {
                if f.is_some() {
                    x.push_str(&data(tag, f.as_deref()));
                }
            }
        }
        if let Some(v) = val.filter(|v| v.is_finite()) {
            let _ = write!(x, "<c:val val=\"{}\"/>", num(v));
        }
        let color = e.color.as_ref().and_then(|c| srgb(c, theme));
        if color.is_some() || e.width.is_some() || e.dash.is_some() {
            let _ = write!(x, "<c:spPr>{}</c:spPr>", line_xml(color, e.width, e.dash));
        }
        x.push_str("</c:errBars>");
    }
    x
}
