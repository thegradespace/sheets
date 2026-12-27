//! Axis limits, log scales, error bars, single points, label contents and dashes, as drawn.

use gridcraft_model::{AxisFormat, DataLabels, ErrorAmount, ErrorBarSides, ErrorBars, LabelPosition, PointFormat, Series};

use super::*;
use crate::axis::axis_scale;
use crate::{ErrorBarData, PointData};

const W: f32 = 480.0;
const H: f32 = 300.0;

fn plain(kind: ChartKind) -> Chart {
    Chart { title: Some(String::new()), legend: LegendPos::None, data_labels: false, x_title: None, y_title: None, ..chart(kind) }
}

fn data(kind: ChartKind, values: &[f64]) -> ChartData {
    ChartData {
        categories: (0..values.len()).map(|i| format!("C{i}")).collect(),
        series: vec![SeriesData { number_format: "General".into(), ..series("Sales", values, RED, kind) }],
        ..ChartData::default()
    }
}
const RED: Rgba = [200, 0, 0, 255];

fn draw(c: &Chart, d: &ChartData) -> Vec<Prim> {
    render(c, d, W, H, &ApproxMeasure)
}
fn words(p: &[Prim]) -> Vec<String> {
    p.iter().filter_map(|p| if let Prim::Text { text, .. } = p { Some(text.clone()) } else { None }).collect()
}
fn text_at(p: &[Prim], t: &str) -> [f32; 2] {
    p.iter().find_map(|p| if let Prim::Text { text, x, y, .. } = p { (text == t).then_some([*x, *y]) } else { None }).unwrap()
}
fn axis(min: Option<f64>, max: Option<f64>, major: Option<f64>) -> AxisFormat {
    AxisFormat { min, max, major, ..AxisFormat::default() }
}

#[test]
fn set_limits_and_steps_are_kept_and_the_rest_fits_them() {
    let scale = |lo, hi, f: AxisFormat| axis_scale(lo, hi, true, None, &f);
    assert_eq!(scale(60.0, 95.0, axis(Some(50.0), Some(100.0), Some(25.0))).ticks(), [50.0, 75.0, 100.0]);
    // Only the bottom set: the top is still automatic, a whole number of steps up.
    let s = scale(60.0, 95.0, axis(Some(50.0), None, None));
    assert_eq!((s.min, s.max, s.step), (50.0, 100.0, 10.0));
    let s = scale(0.0, 95.0, axis(None, None, Some(30.0)));
    assert_eq!((s.min, s.max), (0.0, 120.0));
    // A maximum between two steps: the last line is the one below it.
    assert_eq!(scale(0.0, 95.0, axis(Some(0.0), Some(70.0), Some(30.0))).ticks(), [0.0, 30.0, 60.0]);
    // Limits the wrong way round, or not numbers, are ignored.
    for f in [axis(Some(9.0), Some(1.0), None), axis(Some(f64::NAN), None, Some(-1.0))] {
        assert_eq!(scale(0.0, 95.0, f), nice_scale(0.0, 95.0, true));
    }
    // A step far too small for the range can't draw thousands of lines.
    assert!(scale(0.0, 1e9, axis(None, None, Some(1.0))).ticks().len() <= 51);
    assert!(scale(0.0, 1e300, axis(Some(-1e300), Some(1e300), Some(1e-300))).ticks().len() <= 51);
}

#[test]
fn a_log_axis_steps_by_powers() {
    let log = |f: AxisFormat, lo, hi, lowest| axis_scale(lo, hi, true, lowest, &AxisFormat { log_base: Some(10.0), ..f });
    let s = log(AxisFormat::default(), 0.0, 9000.0, Some(12.0));
    assert_eq!(s.ticks(), [1.0, 10.0, 100.0, 1000.0, 10000.0]);
    assert!((s.frac(100.0) - 0.5).abs() < 1e-6);
    // Zero has no place on it, and stands on the axis.
    assert_eq!(s.frac(0.0), 0.0);
    assert_eq!(log(AxisFormat::default(), 0.0, 2.0, Some(0.05)).min, 0.01);
    // Nothing above zero: an ordinary axis.
    assert_eq!(log(AxisFormat::default(), -5.0, 0.0, None).log, None);
    let r = Scale { reversed: true, ..s };
    assert!((r.frac(1000.0) - 0.25).abs() < 1e-6 && r.frac(10000.0) == 0.0);
}

#[test]
fn bars_stop_at_the_axis_and_lines_are_cut_there() {
    let d = data(ChartKind::ColumnClustered, &[20.0, 75.0, 400.0]);
    let mut c = plain(ChartKind::ColumnClustered);
    c.axes.y = axis(Some(50.0), Some(100.0), Some(25.0));
    let p = draw(&c, &d);
    assert!(words(&p).iter().filter(|w| ["50", "75", "100"].contains(&w.as_str())).count() == 3, "{:?}", words(&p));
    let (top, bottom) = (text_at(&p, "100")[1], text_at(&p, "50")[1]);
    let bars: Vec<(f32, f32)> =
        p.iter().filter_map(|p| if let Prim::Rect { y, h, fill: Some(RED), .. } = p { Some((*y, y + h)) } else { None }).collect();
    // The 20 is below the axis and has no bar; the 400 ends at the top.
    assert_eq!(bars.len(), 2);
    assert!((bars[0].0 - (top + bottom) / 2.0).abs() < 0.6 && (bars[1].0 - top).abs() < 0.6, "{bars:?} {top} {bottom}");
    let mut c = plain(ChartKind::Line);
    c.axes.y = axis(Some(50.0), Some(100.0), Some(25.0));
    let p = draw(&c, &data(ChartKind::Line, &[20.0, 75.0, 400.0]));
    let line = p.iter().find_map(|p| if let Prim::Line { pts, color: RED, .. } = p { Some(pts.clone()) } else { None }).unwrap();
    assert!(line.iter().all(|q| q[1] >= top - 0.6 && q[1] <= bottom + 0.6), "{line:?}");
    // It enters from below part of the way to the second point, at its true slope.
    let (x0, x1) = (text_at(&p, "C0")[0], text_at(&p, "C1")[0]);
    assert!((line[0][0] - (x0 + (x1 - x0) * 30.0 / 55.0)).abs() < 1.0, "{line:?}");
}

#[test]
fn categories_in_reverse_order_take_their_bars_along() {
    for kind in [ChartKind::ColumnClustered, ChartKind::BarClustered] {
        let mut c = plain(kind);
        c.axes.x.reversed = true;
        let p = draw(&c, &data(kind, &[10.0, 20.0, 30.0]));
        let along = usize::from(kind == ChartKind::BarClustered);
        let (first, last) = (text_at(&p, "C0")[along], text_at(&p, "C2")[along]);
        // Columns run right to left, bars from the top down.
        assert_eq!(first > last, along == 0);
        let bar = p
            .iter()
            .filter_map(|p| if let Prim::Rect { x, y, w, h, fill: Some(RED), .. } = p { Some([x + w / 2.0, y + h / 2.0, w.max(*h)]) } else { None })
            .max_by(|a, b| a[2].total_cmp(&b[2]))
            .unwrap();
        assert!((bar[along] - last).abs() < 1.0, "{kind:?}");
    }
}

#[test]
fn error_bars_have_the_length_asked_for() {
    let mut wb = Workbook::new();
    let sh = wb.sheet_mut(0).unwrap();
    for (r, v) in [2.0, 4.0, 6.0].into_iter().enumerate() {
        sh.set_value(CellRef::new(r as u32, 0), Value::Number(v));
        sh.set_value(CellRef::new(r as u32, 1), Value::Number(v / 10.0));
    }
    let ends = |amount: ErrorAmount, sides| {
        let bars = vec![ErrorBars { amount, sides, ..ErrorBars::default() }];
        let c = Chart { series: vec![Series { values: "A1:A3".into(), error_bars: bars, ..Series::default() }], ..plain(ChartKind::Line) };
        let e = resolve(&wb, 0, &c).series[0].error_bars.first().cloned().unwrap();
        (e.low[2].unwrap(), e.high[2].unwrap())
    };
    use ErrorBarSides::*;
    let custom = |minus: Option<&str>| ErrorAmount::Custom { plus: Some("B1:B3".into()), minus: minus.map(str::to_string) };
    assert_eq!(ends(ErrorAmount::Fixed(1.5), Both), (4.5, 7.5));
    assert_eq!(ends(ErrorAmount::Percentage(50.0), Plus), (6.0, 9.0));
    // About the mean of the series, 4, whose deviation is 2.
    assert_eq!(ends(ErrorAmount::StandardDeviation(2.0), Minus), (0.0, 4.0));
    assert_eq!(ends(ErrorAmount::StandardError, Plus).1, 6.0 + 2.0 / 3f64.sqrt());
    assert_eq!(ends(custom(Some("{1}")), Both), (5.0, 6.6));
    assert_eq!(ends(custom(None), Both), (6.0, 6.6));
}

#[test]
fn an_error_bar_stands_on_its_column_and_the_axis_makes_room() {
    let mut d = data(ChartKind::ColumnClustered, &[100.0, 50.0]);
    d.series[0].error_bars = vec![ErrorBarData {
        low: vec![Some(90.0), Some(40.0)],
        high: vec![Some(190.0), Some(60.0)],
        low_cap: true,
        high_cap: true,
        color: [1, 2, 3, 255],
        ..ErrorBarData::default()
    }];
    let p = draw(&plain(ChartKind::ColumnClustered), &d);
    assert!(words(&p).contains(&"200".to_string()), "{:?}", words(&p));
    let lines: Vec<&Vec<[f32; 2]>> =
        p.iter().filter_map(|p| if let Prim::Line { pts, color: [1, 2, 3, 255], .. } = p { Some(pts) } else { None }).collect();
    // A stem and two caps each.
    assert_eq!(lines.len(), 6);
    let bar = p.iter().find_map(|p| if let Prim::Rect { x, w, fill: Some(RED), .. } = p { Some(x + w / 2.0) } else { None }).unwrap();
    assert!((lines[0][0][0] - bar).abs() < 0.1 && lines[0][0][0] == lines[0][1][0]);
    // On a stack the bar moves up with it.
    let mut d = data(ChartKind::ColumnStacked, &[100.0]);
    let mut on_top = series("B", &[100.0], [0, 0, 200, 255], ChartKind::ColumnStacked);
    on_top.error_bars = vec![ErrorBarData { low: vec![Some(100.0)], high: vec![Some(150.0)], color: [1, 2, 3, 255], ..ErrorBarData::default() }];
    d.series.push(on_top);
    let p = draw(&plain(ChartKind::ColumnStacked), &d);
    let stem = p.iter().find_map(|p| if let Prim::Line { pts, color: [1, 2, 3, 255], .. } = p { Some(pts.clone()) } else { None }).unwrap();
    assert!((stem[0][1] - text_at(&p, "200")[1]).abs() < 0.6, "{stem:?}");
}

#[test]
fn a_slice_keeps_its_colour_and_distance_in_the_pie_and_the_legend() {
    let green = [0, 176, 80, 255];
    let mut d = data(ChartKind::Pie, &[1.0, 1.0, 2.0]);
    d.series[0].points = vec![PointData { index: 2, color: Some(green), explosion: Some(25) }];
    let c = Chart { legend: LegendPos::Right, ..plain(ChartKind::Pie) };
    let p = draw(&c, &d);
    let wedges: Vec<(f32, f32, Rgba)> =
        p.iter().filter_map(|p| if let Prim::Wedge { cx, r_outer, fill, .. } = p { Some((*cx, *r_outer, *fill)) } else { None }).collect();
    assert_eq!(wedges.len(), 3);
    assert_eq!(wedges[2].2, green);
    // The third slice covers the left half, so it moves left by a quarter of the radius.
    assert!((wedges[0].0 - wedges[2].0 - wedges[0].1 * 0.25).abs() < 0.1, "{wedges:?}");
    assert_eq!(legend_entries(&c, &d)[2].1, green);
}

#[test]
fn labels_say_what_they_are_asked_to() {
    let label = |kind, labels: DataLabels| {
        let mut d = data(kind, &[1.0, 3.0]);
        d.series[0].labels = labels;
        words(&draw(&Chart { data_labels: true, ..plain(kind) }, &d))
    };
    let percent = DataLabels { value: false, percent: true, ..DataLabels::default() };
    assert_eq!(label(ChartKind::Pie, percent.clone()), ["25%", "75%"]);
    assert_eq!(label(ChartKind::Doughnut, DataLabels { number_format: Some("0.0%".into()), ..percent.clone() }), ["25.0%", "75.0%"]);
    // Category over percentage, a line each; outside the pie.
    let both = DataLabels { category: true, position: Some(LabelPosition::OutsideEnd), ..percent.clone() };
    assert_eq!(label(ChartKind::Pie, both), ["C0", "25%", "C1", "75%"]);
    let named = DataLabels { series_name: true, separator: Some(" / ".into()), number_format: Some("0.00".into()), ..DataLabels::default() };
    assert!(label(ChartKind::ColumnClustered, named).contains(&"Sales / 3.00".to_string()));
    // Off for this series, whatever the chart says.
    assert!(label(ChartKind::Pie, DataLabels::none()).is_empty());
}

#[test]
fn a_dashed_line_is_dashed_in_the_plot_and_the_legend() {
    let mut d = data(ChartKind::Line, &[1.0, 3.0]);
    (d.series[0].line_dashed, d.series[0].line_width) = (true, Some(4.0));
    let c = Chart { legend: LegendPos::Bottom, ..plain(ChartKind::Line) };
    let dashes: Vec<f32> =
        draw(&c, &d).iter().filter_map(|p| if let Prim::Line { color: RED, dash: true, width, .. } = p { Some(*width) } else { None }).collect();
    assert_eq!(dashes, [2.0, 4.0]);
}

/// Security: points and error bars of a chart with many of both stay in proportion to it.
#[test]
fn many_formatted_points_draw_in_a_moment() {
    let n = 100_000;
    let mut wb = Workbook::new();
    wb.sheet_mut(0).unwrap().set_value(CellRef::new(0, 0), Value::Number(1.0));
    let points = (0..10_000).map(|i| PointFormat { index: i * 7, explosion: Some(9), ..PointFormat::default() }).collect();
    let s = Series { values: format!("SEQUENCE({n})"), points, error_bars: vec![ErrorBars::default(); 9], ..Series::default() };
    let c = Chart { series: vec![s], ..plain(ChartKind::Line) };
    let d = resolve(&wb, 0, &c);
    assert_eq!((d.series[0].points.len(), d.series[0].error_bars.len()), (10_000, 2));
    assert!(draw(&c, &d).len() < 40_000);
}
