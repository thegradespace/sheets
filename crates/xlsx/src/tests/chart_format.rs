//! Axis limits and steps, error bars, single points, label contents and line dashes: read from a
//! chart as Excel writes it, and saved again once the chart has been edited.

use gridcraft_core::{CellRef, Value};
use gridcraft_model::{
    AxisFormat, Chart, ChartKind, Color, DataLabels, ErrorAmount, ErrorBarSides, ErrorBars, LabelPosition, LineDash, PointFormat, Series, Workbook,
};

use crate::chart::{read_chart, write_chart};
use crate::{read_xlsx, write_xlsx, xml};

const AXES: &str = r##"<c:catAx><c:axId val="1"/><c:scaling><c:orientation val="maxMin"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:logBase val="10"/><c:orientation val="minMax"/><c:max val="5000"/><c:min val="50"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:numFmt formatCode="#,##0" sourceLinked="0"/><c:crossAx val="1"/><c:crossBetween val="between"/><c:majorUnit val="25"/><c:minorUnit val="5"/></c:valAx>"##;

const EMPTY: &str = r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/></c:barChart>"#;

fn chart(plot: &str) -> Chart {
    let x = format!(
        r#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>{plot}</c:plotArea><c:plotVisOnly val="1"/></c:chart></c:chartSpace>"#
    );
    read_chart(&xml::parse(x.as_bytes()).unwrap()).unwrap().0
}

/// `ch` written from the model, with its XML, and read back.
fn saved(ch: &Chart) -> (String, Chart) {
    let mut wb = Workbook::new();
    let sh = wb.sheet_mut(0).unwrap();
    for r in 0..6 {
        sh.set_value(CellRef::new(r, 1), Value::Number(f64::from(r + 1) * 100.0));
    }
    let x = write_chart(&wb, 0, ch, "Book1.xlsx");
    let back = read_chart(&xml::parse(x.as_bytes()).unwrap()).unwrap().0;
    (x, back)
}

#[test]
fn axis_limits_steps_log_and_order_survive_an_edit() {
    let ser = r#"<c:ser><c:idx val="0"/><c:order val="0"/><c:val><c:numRef><c:f>Sheet1!$B$1:$B$6</c:f></c:numRef></c:val></c:ser>"#;
    let mut c = chart(&format!(
        r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{ser}<c:axId val="1"/><c:axId val="2"/></c:barChart>{AXES}"#
    ));
    let y = AxisFormat {
        min: Some(50.0),
        max: Some(5000.0),
        major: Some(25.0),
        minor: Some(5.0),
        log_base: Some(10.0),
        reversed: false,
        number_format: Some("#,##0".into()),
    };
    assert_eq!(c.axes.y, y);
    assert_eq!(c.axes.x, AxisFormat { reversed: true, ..AxisFormat::default() });
    assert_eq!(c.axes.y2, AxisFormat::default());
    c.title = Some("Edited".into());
    let (x, back) = saved(&c);
    assert_eq!(back.axes, c.axes);
    assert!(x.contains(r#"<c:logBase val="10"/><c:orientation val="minMax"/><c:max val="5000"/><c:min val="50"/></c:scaling>"#), "{x}");
    assert!(x.contains(r#"<c:crossBetween val="between"/><c:majorUnit val="25"/><c:minorUnit val="5"/></c:valAx>"#), "{x}");
}

#[test]
fn error_bars_survive_an_edit_and_follow_their_cells() {
    let bars = r#"<c:errBars><c:errDir val="x"/><c:errBarType val="minus"/><c:errValType val="percentage"/><c:noEndCap val="1"/><c:val val="5"/></c:errBars><c:errBars><c:errDir val="y"/><c:errBarType val="both"/><c:errValType val="cust"/><c:noEndCap val="0"/><c:plus><c:numRef><c:f>Sheet1!$C$1:$C$6</c:f></c:numRef></c:plus><c:minus><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>3</c:v></c:pt></c:numLit></c:minus><c:spPr><a:ln w="12700"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill><a:prstDash val="dash"/></a:ln></c:spPr></c:errBars>"#;
    let c = chart(&format!(
        r#"<c:scatterChart><c:scatterStyle val="lineMarker"/><c:ser><c:idx val="0"/><c:order val="0"/>{bars}<c:xVal><c:numRef><c:f>Sheet1!$A$1:$A$6</c:f></c:numRef></c:xVal><c:yVal><c:numRef><c:f>Sheet1!$B$1:$B$6</c:f></c:numRef></c:yVal></c:ser><c:axId val="1"/><c:axId val="2"/></c:scatterChart>"#
    ));
    let expected = vec![
        ErrorBars { horizontal: true, sides: ErrorBarSides::Minus, amount: ErrorAmount::Percentage(5.0), no_end_cap: true, ..ErrorBars::default() },
        ErrorBars {
            amount: ErrorAmount::Custom { plus: Some("Sheet1!$C$1:$C$6".into()), minus: Some("{3}".into()) },
            color: Some(Color::Rgb(0xC00000)),
            width: Some(1.0),
            dash: Some(LineDash::Dash),
            ..ErrorBars::default()
        },
    ];
    assert_eq!(c.series[0].error_bars, expected);
    assert_eq!(saved(&c).1.series[0].error_bars, expected);
    // The cells an error bar reads are the chart's references like any other.
    let mut s = c.series[0].clone();
    assert_eq!(s.references().count(), 4);
    s.references_mut().for_each(|r| *r = r.replace("Sheet1", "Data"));
    assert!(matches!(&s.error_bars[1].amount, ErrorAmount::Custom { plus: Some(p), .. } if p == "Data!$C$1:$C$6"));
    // Every other length, on a column (which names no direction).
    let amounts = [ErrorAmount::Fixed(2.5), ErrorAmount::StandardDeviation(2.0), ErrorAmount::StandardError];
    for (amount, sides) in amounts.into_iter().zip([ErrorBarSides::Plus, ErrorBarSides::Minus, ErrorBarSides::Both]) {
        let mut c = Chart { kind: ChartKind::ColumnClustered, ..c.clone() };
        c.series[0].error_bars = vec![ErrorBars { amount, sides, ..ErrorBars::default() }];
        let (x, back) = saved(&c);
        assert!(!x.contains("errDir"));
        assert_eq!(back.series[0].error_bars, c.series[0].error_bars);
    }
}

#[test]
fn slices_and_percentage_labels_survive_an_edit() {
    let c = chart(
        r#"<c:pieChart><c:varyColors val="1"/><c:ser><c:idx val="0"/><c:order val="0"/><c:explosion val="4"/><c:dPt><c:idx val="1"/><c:bubble3D val="0"/><c:explosion val="20"/><c:spPr><a:solidFill><a:srgbClr val="FFC000"/></a:solidFill></c:spPr></c:dPt><c:dPt><c:idx val="2"/><c:bubble3D val="0"/></c:dPt><c:dLbls><c:numFmt formatCode="0.0%" sourceLinked="0"/><c:dLblPos val="outEnd"/><c:showLegendKey val="0"/><c:showVal val="0"/><c:showCatName val="1"/><c:showSerName val="0"/><c:showPercent val="1"/><c:showBubbleSize val="0"/><c:separator>
</c:separator></c:dLbls><c:val><c:numRef><c:f>Sheet1!$B$1:$B$6</c:f></c:numRef></c:val></c:ser><c:firstSliceAng val="0"/></c:pieChart>"#,
    );
    let s = &c.series[0];
    assert!(c.data_labels);
    assert_eq!(s.explosion, 4);
    // A point that only repeats the defaults isn't kept.
    assert_eq!(s.points, [PointFormat { index: 1, color: Some(Color::Rgb(0xFFC000)), explosion: Some(20) }]);
    let labels = s.labels.clone().unwrap();
    assert_eq!((labels.value, labels.percent, labels.category, labels.position), (false, true, true, Some(LabelPosition::OutsideEnd)));
    assert_eq!((labels.separator.as_deref(), labels.number_format.as_deref()), (Some("\n"), Some("0.0%")));
    let (_, back) = saved(&c);
    assert_eq!((&back.series[0].points, back.series[0].explosion, &back.series[0].labels), (&s.points, 4, &s.labels));
    assert!(back.data_labels);
    // Turned off, the labels go; the slices stay.
    let (_, off) = saved(&Chart { data_labels: false, ..c.clone() });
    assert!(!off.data_labels && off.series[0].labels.is_none() && off.series[0].points == s.points);
}

/// A position that a kind of chart doesn't allow makes Excel call the file damaged.
#[test]
fn a_label_position_the_kind_does_not_allow_is_left_out() {
    let labels = Some(DataLabels { position: Some(LabelPosition::OutsideEnd), ..DataLabels::default() });
    let series = vec![Series { values: "Sheet1!$B$1:$B$6".into(), labels, ..Series::default() }];
    let plain = chart(EMPTY);
    for (kind, kept) in [
        (ChartKind::ColumnClustered, true),
        (ChartKind::ColumnStacked, false),
        (ChartKind::LineMarkers, false),
        (ChartKind::Pie, true),
        (ChartKind::Doughnut, false),
        (ChartKind::Area, false),
        (ChartKind::Radar, false),
    ] {
        let c = Chart { kind, data_labels: true, series: series.clone(), ..plain.clone() };
        assert_eq!(saved(&c).0.contains("dLblPos"), kept, "{kind:?}");
    }
}

#[test]
fn a_dashed_line_and_one_labelled_series_survive_an_edit() {
    let ser = |i: u32, extra: &str, labels: &str| {
        format!(
            r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:spPr><a:ln w="{extra}<a:round/></a:ln></c:spPr><c:marker><c:symbol val="none"/></c:marker>{labels}<c:val><c:numRef><c:f>Sheet1!$B$1:$B$6</c:f></c:numRef></c:val></c:ser>"#
        )
    };
    let on = r#"<c:dLbls><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls>"#;
    let c = chart(&format!(
        r#"<c:lineChart><c:grouping val="standard"/>{}{}<c:axId val="1"/><c:axId val="2"/></c:lineChart>{AXES}"#,
        ser(0, r#"38100"><a:prstDash val="sysDash"/>"#, on),
        ser(1, r#"28575">"#, "")
    ));
    for c in [&c, &saved(&c).1] {
        assert!(c.data_labels);
        assert_eq!((c.series[0].line_width, c.series[0].line_dash, &c.series[0].labels), (Some(3.0), Some(LineDash::SysDash), &None));
        assert_eq!((c.series[1].line_width, c.series[1].line_dash, &c.series[1].labels), (None, None, &Some(DataLabels::none())));
    }
}

#[test]
fn a_whole_workbook_keeps_the_settings_of_an_edited_chart() {
    let mut wb = Workbook::new();
    let sh = wb.sheet_mut(0).unwrap();
    let mut c = chart(EMPTY);
    c.kind = ChartKind::ColumnClustered;
    c.axes.y = AxisFormat { min: Some(-5.0), max: Some(120.0), major: Some(12.5), ..AxisFormat::default() };
    c.series = vec![Series {
        values: "Sheet1!$B$1:$B$3".into(),
        error_bars: vec![ErrorBars::default()],
        points: vec![PointFormat { index: 2, color: Some(Color::Rgb(0x00B050)), explosion: None }],
        ..Series::default()
    }];
    (c.anchor.width, c.anchor.height) = (400.0, 300.0);
    sh.charts.push(c.clone());
    let (mut wb, _) = read_xlsx(&write_xlsx(&wb).unwrap()).unwrap();
    wb.sheet_mut(0).unwrap().charts[0].gridlines = true;
    let (wb, _) = read_xlsx(&write_xlsx(&wb).unwrap()).unwrap();
    let back = &wb.sheet(0).unwrap().charts[0];
    assert_eq!((&back.axes, &back.series[0].error_bars, &back.series[0].points), (&c.axes, &c.series[0].error_bars, &c.series[0].points));
}
