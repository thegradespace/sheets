//! Shapes the model holds only in part are saved as the file had them: groups, special shapes,
//! links, macros; and an edit replaces only what it changed.

use std::io::Read;
use std::sync::Arc;

use gridcraft_core::CellRef;
use gridcraft_model::{Color, Shape, ShapeKind, Sheet, Workbook};

use super::minimal;
use crate::{read_xlsx, write_xlsx};

const PNG: &str = "not really a picture";

fn anchor(row: u32, object: &str) -> String {
    format!(
        "<xdr:twoCellAnchor><xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>{object}<xdr:clientData fPrintsWithSheet=\"0\"/></xdr:twoCellAnchor>",
        row + 4
    )
}

fn sp(id: u32, attrs: &str, prst: &str, x: i64, y: i64, more: &str, text: &str) -> String {
    format!(
        "<xdr:sp macro=\"[0]!Go\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"{id}\" name=\"S{id}\"{attrs}>{more}</xdr:cNvPr><xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"100\" cy=\"50\"/></a:xfrm><a:prstGeom prst=\"{prst}\"><a:avLst/></a:prstGeom></xdr:spPr><xdr:style><a:lnRef idx=\"2\"><a:schemeClr val=\"accent2\"/></a:lnRef><a:fillRef idx=\"1\"><a:schemeClr val=\"accent1\"/></a:fillRef><a:effectRef idx=\"0\"><a:schemeClr val=\"accent1\"/></a:effectRef><a:fontRef idx=\"minor\"><a:schemeClr val=\"lt1\"/></a:fontRef></xdr:style><xdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr b=\"1\"/><a:t>{text}</a:t></a:r><a:r><a:rPr i=\"1\"/><a:t> two</a:t></a:r></a:p></xdr:txBody></xdr:sp>"
    )
}

fn book() -> Workbook {
    let link = "<a:hlinkClick r:id=\"rId7\"/>";
    let group = format!(
        "<xdr:grpSp><xdr:nvGrpSpPr><xdr:cNvPr id=\"5\" name=\"Group\"/><xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"1000\" cy=\"1000\"/><a:chOff x=\"100\" y=\"100\"/><a:chExt cx=\"200\" cy=\"100\"/></a:xfrm></xdr:grpSpPr>{}{}<xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"8\" name=\"P\"/><xdr:cNvPicPr/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=\"rId3\"/></xdr:blipFill><xdr:spPr/></xdr:pic></xdr:grpSp>",
        sp(6, "", "mathPlus", 100, 100, link, "in"),
        sp(7, "", "ellipse", 200, 150, "", "last"),
    );
    let control = "<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\"><mc:Choice xmlns:a14=\"http://schemas.microsoft.com/office/drawing/2010/main\" Requires=\"a14\">".to_string()
        + &anchor(20, &sp(1025, " hidden=\"1\"", "rect", 0, 0, "<a:extLst><a:ext uri=\"{63B3BB69-23CF-44E3-9099-C40C66FF867C}\"><a14:compatExt spid=\"_x0000_s1025\"/></a:ext></a:extLst>", ""))
        + "</mc:Choice><mc:Fallback/></mc:AlternateContent>";
    let drawing = format!(
        "<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{}{}{}{control}</xdr:wsDr>",
        anchor(1, &group),
        anchor(8, &sp(2, "", "wedgeRoundRectCallout", 0, 0, link, "one")),
        anchor(
            40,
            "<xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"30\" name=\"P\" descr=\"d\"><a:hlinkClick r:id=\"rId7\"/></xdr:cNvPr><xdr:cNvPicPr/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed=\"rId3\"/><a:srcRect l=\"25000\" b=\"50000\"/></xdr:blipFill><xdr:spPr><a:prstGeom prst=\"ellipse\"/></xdr:spPr></xdr:pic>"
        ) + &anchor(14, &sp(3, " hidden=\"1\"", "rect", 0, 0, "", "unseen")),
    );
    let rels = |inner: &str| format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{inner}</Relationships>");
    let ns = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let bytes = minimal(
        r#"<sheetData/><drawing r:id="rId1"/>"#,
        &[
            (
                "xl/worksheets/_rels/sheet1.xml.rels",
                &rels(&format!("<Relationship Id=\"rId1\" Type=\"{ns}/drawing\" Target=\"../drawings/drawing1.xml\"/>")),
            ),
            ("xl/drawings/drawing1.xml", &drawing),
            (
                "xl/drawings/_rels/drawing1.xml.rels",
                &rels(&format!(
                    "<Relationship Id=\"rId3\" Type=\"{ns}/image\" Target=\"../media/image9.xml\"/><Relationship Id=\"rId7\" Type=\"{ns}/hyperlink\" Target=\"https://example.com/\" TargetMode=\"External\"/>"
                )),
            ),
            ("xl/media/image9.xml", PNG),
        ],
        "",
        "",
    );
    read_xlsx(&bytes).unwrap().0
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap_or_else(|_| panic!("{name}")).read_to_string(&mut s).unwrap();
    s
}

fn change(wb: &mut Workbook, f: impl FnOnce(&mut Sheet)) {
    f(Arc::make_mut(&mut wb.sheets[0]));
}

fn of(wb: &Workbook, kind: ShapeKind) -> &Shape {
    wb.sheets[0].shapes.iter().find(|s| s.kind == kind).unwrap()
}

#[test]
fn a_group_is_read_as_one_object_and_saved_whole() {
    let wb = book();
    let shapes = &wb.sheets[0].shapes;
    assert_eq!(shapes.len(), 3, "the group, the callout and the hidden shape; not the form control's stand-in");
    let group = of(&wb, ShapeKind::Group);
    let items = group.items();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].rect, [0.0, 0.0, 0.5, 0.5]);
    assert_eq!(items[1].rect, [0.5, 0.5, 0.5, 0.5]);
    assert_eq!((items[1].shape.kind, items[1].shape.text.as_str()), (ShapeKind::Ellipse, "last two"));
    assert_eq!(items[0].shape.fill, Color::Theme(4, 0), "the colour of its style");
    assert_eq!(shapes.iter().filter(|s| s.is_hidden()).count(), 1);

    let bytes = write_xlsx(&wb).unwrap();
    let xml = part(&bytes, "xl/drawings/drawing1.xml");
    for kept in [
        "<xdr:grpSp>",
        "prst=\"mathPlus\"",
        "prst=\"wedgeRoundRectCallout\"",
        "macro=\"[0]!Go\"",
        "<xdr:pic>",
        "hidden=\"1\"",
        "fPrintsWithSheet=\"0\"",
    ] {
        assert!(xml.contains(kept), "{kept}: {xml}");
    }
    assert!(!xml.contains("s1025"), "{xml}");
    let rels = part(&bytes, "xl/drawings/_rels/drawing1.xml.rels");
    assert_eq!(rels.matches("https://example.com/").count(), 3, "{rels}");
    assert_eq!(part(&bytes, "xl/media/image2.xml"), PNG);
    // Every id the drawing uses exists.
    for id in xml.split("r:id=\"").chain(xml.split("r:embed=\"")).skip(1).filter_map(|s| s.split('"').next()).filter(|s| s.starts_with("rId")) {
        assert!(rels.contains(&format!("Id=\"{id}\"")), "{id}: {rels}");
    }
    let again = read_xlsx(&bytes).unwrap().0;
    assert_eq!(of(&again, ShapeKind::Group).items(), items);
}

#[test]
fn an_edit_replaces_only_what_it_changed() {
    let mut wb = book();
    change(&mut wb, |s| {
        let c = s.shapes.iter_mut().find(|s| s.text == "one two").unwrap();
        c.fill = Color::Rgb(0x010203);
        c.anchor.width *= 2.0;
        c.anchor.cell = CellRef::new(30, 2);
    });
    let xml = part(&write_xlsx(&wb).unwrap(), "xl/drawings/drawing1.xml");
    assert!(
        xml.contains("prst=\"wedgeRoundRectCallout\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"010203\"/></a:solidFill></xdr:spPr>"),
        "{xml}"
    );
    assert!(xml.contains("<a:ext cx=\"200\" cy=\"50\"/>") && xml.contains("<xdr:row>30</xdr:row>"), "{xml}");
    assert!(xml.contains("<a:rPr i=\"1\"/><a:t> two</a:t>"), "the text is as it was: {xml}");

    change(&mut wb, |s| s.shapes.iter_mut().find(|s| s.text == "one two").unwrap().text = "new".into());
    let xml = part(&write_xlsx(&wb).unwrap(), "xl/drawings/drawing1.xml");
    assert!(xml.contains("prst=\"wedgeRoundRectCallout\"") && xml.contains(">new</a:t>") && !xml.contains(">one</a:t>"), "{xml}");
}

#[test]
fn a_copied_group_gets_ids_of_its_own() {
    let mut wb = book();
    change(&mut wb, |s| {
        let mut copy = s.shapes.iter().find(|s| s.kind == ShapeKind::Group).unwrap().clone();
        copy.id = 900;
        s.shapes.push(copy);
    });
    let xml = part(&write_xlsx(&wb).unwrap(), "xl/drawings/drawing1.xml");
    assert_eq!(xml.matches("<xdr:grpSp>").count(), 2);
    let mut ids: Vec<&str> = xml.split("<xdr:cNvPr id=\"").skip(1).filter_map(|s| s.split('"').next()).collect();
    let n = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), n, "{xml}");
}

#[test]
fn a_picture_keeps_its_crop_and_look() {
    let mut wb = book();
    let image = &wb.sheets[0].images[0];
    assert_eq!(image.shown(), [0.25, 0.0, 1.0, 0.5]);
    change(&mut wb, |s| s.images[0].alt = "new words".into());
    let bytes = write_xlsx(&wb).unwrap();
    let xml = part(&bytes, "xl/drawings/drawing1.xml");
    for kept in ["<a:srcRect l=\"25000\" b=\"50000\"/>", "prst=\"ellipse\"", "descr=\"new words\""] {
        assert!(xml.contains(kept), "{kept}: {xml}");
    }
    assert_eq!(read_xlsx(&bytes).unwrap().0.sheets[0].images[0].shown(), [0.25, 0.0, 1.0, 0.5]);
    // Another picture put in its place is shown whole.
    change(&mut wb, |s| s.images[0].data = Arc::new(vec![1, 2, 3]));
    assert!(!part(&write_xlsx(&wb).unwrap(), "xl/drawings/drawing1.xml").contains("srcRect"));
}
