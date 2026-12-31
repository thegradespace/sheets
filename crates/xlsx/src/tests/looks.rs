//! Settings Excel 2010 and later keep for data bars and sparklines, and gradient cell fills: each
//! is read, drawn from the model, and written back the same through two saves.
use gridcraft_model::{CfRule, Color, DataBarAxis, DataBarDirection, PatternType, SparklineAxis, SparklineEmpty, SparklineKind, Workbook};

use crate::{read_xlsx, write_xlsx};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";

/// Reads `sheet`, saves it twice, and checks that both saves hold the same as the first read.
fn twice(sheet: &str, styles: &str) -> Workbook {
    let styles = format!(r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{styles}</styleSheet>"#);
    let rel = r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#;
    let (first, report) = read_xlsx(&super::minimal(sheet, &[("xl/styles.xml", &styles)], rel, "")).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let mut last = first.clone();
    for _ in 0..2 {
        let (next, report) = read_xlsx(&write_xlsx(&last).unwrap()).unwrap();
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(next.sheets[0].cond_formats, first.sheets[0].cond_formats);
        assert_eq!(next.sheets[0].sparklines, first.sheets[0].sparklines);
        last = next;
    }
    first
}

#[test]
fn data_bar_settings_survive_two_saves() {
    let bar = |id: &str, attrs: &str, body: &str, range: &str| {
        (
            format!(
                r#"<conditionalFormatting sqref="{range}"><cfRule type="dataBar" priority="{id}"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF63C384"/></dataBar><extLst><ext uri="{{B025F937-C7B1-47D3-B67F-A62EFF666E3E}}" xmlns:x14="{X14}"><x14:id>{{00000000-0000-0000-0000-00000000000{id}}}</x14:id></ext></extLst></cfRule></conditionalFormatting>"#
            ),
            format!(
                r#"<x14:conditionalFormatting xmlns:xm="{XM}"><x14:cfRule type="dataBar" id="{{00000000-0000-0000-0000-00000000000{id}}}"><x14:dataBar {attrs}><x14:cfvo type="autoMin"/><x14:cfvo type="autoMax"/>{body}</x14:dataBar></x14:cfRule><xm:sqref>{range}</xm:sqref></x14:conditionalFormatting>"#
            ),
        )
    };
    let (a, ax) = bar(
        "1",
        r#"minLength="0" maxLength="100" border="1" negativeBarBorderColorSameAsPositive="0""#,
        r#"<x14:borderColor rgb="FF63C384"/><x14:negativeFillColor rgb="FFC00000"/><x14:negativeBorderColor theme="5"/><x14:axisColor rgb="FF7F7F7F"/>"#,
        "A1:A3",
    );
    let (b, bx) =
        bar("2", r#"minLength="5" maxLength="80" direction="rightToLeft" negativeBarColorSameAsPositive="1" axisPosition="middle""#, "", "B1:B3");
    let sheet = format!(
        r#"<sheetData><row r="1"><c r="A1"><v>-5</v></c><c r="B1"><v>5</v></c></row></sheetData>{a}{b}<extLst><ext uri="{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}" xmlns:x14="{X14}"><x14:conditionalFormattings>{ax}{bx}</x14:conditionalFormattings></ext></extLst>"#
    );
    let wb = twice(&sheet, "");
    let look = |i: usize| match &wb.sheets[0].cond_formats[i].rule {
        CfRule::DataBar { look: Some(look), .. } => look.clone(),
        r => panic!("{r:?}"),
    };
    let (a, b) = (look(0), look(1));
    assert_eq!((a.min_length, a.max_length, a.auto_min, a.auto_max), (0, 100, true, true));
    assert_eq!((a.border, a.negative), (Some(Color::Rgb(0x63C384)), Some(Color::Rgb(0xC00000))));
    assert_eq!((a.negative_border, a.axis_color), (Some(Color::Theme(5, 0)), Some(Color::Rgb(0x7F7F7F))));
    assert_eq!((b.min_length, b.max_length, b.axis, b.direction), (5, 80, DataBarAxis::Middle, DataBarDirection::RightToLeft));
    assert_eq!((b.border, b.negative), (None, None));
}

#[test]
fn sparkline_groups_survive_two_saves() {
    let sheet = format!(
        r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>-2</v></c></row></sheetData><extLst><ext uri="{{05C60535-1F16-4fd2-B633-F4F36F0B64E0}}" xmlns:x14="{X14}"><x14:sparklineGroups xmlns:xm="{XM}"><x14:sparklineGroup manualMax="10" lineWeight="2.25" dateAxis="1" displayEmptyCellsAs="span" markers="1" high="1" low="1" first="1" last="1" negative="1" displayXAxis="1" displayHidden="1" minAxisType="group" maxAxisType="custom" rightToLeft="1"><x14:colorSeries rgb="FF376092"/><x14:colorNegative rgb="FFD00000"/><x14:colorAxis rgb="FF000001"/><x14:colorMarkers rgb="FF000002"/><x14:colorFirst rgb="FF000003"/><x14:colorLast rgb="FF000004"/><x14:colorHigh rgb="FF000005"/><x14:colorLow rgb="FF000006"/><xm:f>Data!A3:B3</xm:f><x14:sparklines><x14:sparkline><xm:f>Data!A1:B1</xm:f><xm:sqref>D1</xm:sqref></x14:sparkline><x14:sparkline><xm:f>Data!A2:B2</xm:f><xm:sqref>D2</xm:sqref></x14:sparkline></x14:sparklines></x14:sparklineGroup><x14:sparklineGroup type="column"><x14:colorSeries theme="4"/><x14:sparklines><x14:sparkline><xm:f>Data!A1:B1</xm:f><xm:sqref>E1</xm:sqref></x14:sparkline></x14:sparklines></x14:sparklineGroup></x14:sparklineGroups></ext></extLst>"#
    );
    let wb = twice(&sheet, "");
    let [one, two, column] = &wb.sheets[0].sparklines[..] else { panic!("three sparklines") };
    let look = one.look.as_deref().unwrap();
    assert_eq!(one.look, two.look);
    assert!(one.markers && look.show_high && look.show_low && look.show_first && look.show_last && look.show_negative);
    assert!(look.show_axis && look.show_hidden && look.right_to_left);
    assert_eq!((look.weight, look.min, look.max), (Some(2.25), SparklineAxis::Group, SparklineAxis::Fixed(10.0)));
    assert_eq!((look.color_negative, look.color_low), (Some(Color::Rgb(0xD00000)), Some(Color::Rgb(6))));
    assert_eq!((look.empty, look.dates.as_deref()), (SparklineEmpty::Span, Some("Data!A3:B3")));
    assert_eq!((column.kind, column.look.as_ref().map(|l| l.empty)), (SparklineKind::Column, Some(SparklineEmpty::Zero)));
    // The pair stays one group in the file.
    let xml = super::slicers::part_text(&write_xlsx(&wb).unwrap(), "xl/worksheets/sheet1.xml");
    assert_eq!(xml.matches("<x14:sparklineGroup ").count() + xml.matches("<x14:sparklineGroup>").count(), 2, "{xml}");
}

#[test]
fn gradient_fills_survive_two_saves() {
    let styles = r#"<fills count="4"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><gradientFill degree="90"><stop position="0"><color rgb="FFFF0000"/></stop><stop position="0.5"><color theme="4"/></stop><stop position="1"><color rgb="FF0000FF"/></stop></gradientFill></fill><fill><gradientFill type="path" left="0.5" right="0.5" top="0.5" bottom="0.5"><stop position="0"><color rgb="FFFFFFFF"/></stop><stop position="1"><color rgb="FF00FF00"/></stop></gradientFill></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="3"><xf/><xf fillId="2" applyFill="1"/><xf fillId="3" applyFill="1"/></cellXfs>"#;
    let sheet = r#"<sheetData><row r="1"><c r="A1" s="1"/><c r="B1" s="2"/></row></sheetData>"#;
    let wb = twice(sheet, styles);
    let mut now = wb.clone();
    for _ in 0..2 {
        let fill = |cell: &str| now.styles.get(now.sheets[0].style_id(gridcraft_core::CellRef::parse(cell).unwrap())).fill.clone();
        let (line, path) = (fill("A1"), fill("B1"));
        assert_eq!((line.pattern, line.fg, line.bg), (PatternType::Gradient, Color::Rgb(0xFF0000), Color::Rgb(0x0000FF)));
        let g = line.gradient().unwrap();
        assert_eq!((g.path, g.angle), (false, 90_000));
        assert_eq!(g.stops, [(0, Color::Rgb(0xFF0000)), (500_000, Color::Theme(4, 0)), (1_000_000, Color::Rgb(0x0000FF))]);
        // Down the cell, not across it.
        assert_eq!((g.position(0.2, 0.0), g.position(0.9, 1.0)), (0.0, 1.0));
        let p = path.gradient().unwrap();
        assert_eq!((p.path, p.inner), (true, [500_000; 4]));
        assert_eq!((p.position(0.5, 0.5), p.position(0.0, 0.5), p.position(0.5, 1.0)), (0.0, 1.0, 1.0));
        now = read_xlsx(&write_xlsx(&now).unwrap()).unwrap().0;
    }
}
