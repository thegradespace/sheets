//! Rich text runs (`<r><rPr/><t/></r>`) of shared strings, inline strings and notes.
//! Behaviour reference: ISO/IEC 29500-1 §18.4.4 `r` and §18.4.7 `rPr`.

use std::fmt::Write as _;

use gridcraft_model::{Color, Font, RichText, Underline, VertAlign};

use crate::xml::{El, decode_xstring, esc_attr, num, t_el};

/// The runs of a string item. Text directly in the item counts as a run without formatting.
pub fn read(e: &El, base: &Font, palette: &[u32]) -> RichText {
    let mut runs = Vec::new();
    for c in &e.children {
        match c.name.as_str() {
            "t" => runs.push((decode_xstring(&c.text), None)),
            "r" => {
                let text = decode_xstring(&c.kids("t").map(|t| t.text.as_str()).collect::<String>());
                runs.push((text, c.child("rPr").map(|p| run_font(p, base, palette))));
            }
            _ => {}
        }
    }
    RichText::new(base.clone(), runs)
}

/// A run's font. A name or size it leaves out is the cell's.
pub fn run_font(props: &El, base: &Font, palette: &[u32]) -> Font {
    let mut f = crate::styles::read_font(props, palette);
    if props.child("rFont").is_none() {
        f.name.clone_from(&base.name);
        (f.charset, f.family, f.minor) = (base.charset, base.family, base.minor);
    }
    if props.child("sz").is_none() {
        f.size = base.size;
    }
    f
}

/// The `<r>` elements of `rich` on a cell whose font is `current`.
pub fn runs_xml(rich: &RichText, current: &Font, minor_font: &str) -> String {
    let mut s = String::new();
    for (text, font) in rich.parts(current) {
        s.push_str("<r>");
        if let Some(f) = font {
            push_props(&mut s, &f, minor_font);
        }
        s.push_str(&t_el(text));
        s.push_str("</r>");
    }
    s
}

fn push_props(s: &mut String, f: &Font, minor_font: &str) {
    s.push_str("<rPr>");
    for (on, tag) in [(f.bold, "b"), (f.italic, "i"), (f.strike, "strike"), (f.outline, "outline")] {
        if on {
            let _ = write!(s, "<{tag}/>");
        }
    }
    s.push_str(match f.underline {
        Underline::None => "",
        Underline::Single => "<u/>",
        Underline::Double => "<u val=\"double\"/>",
        Underline::SingleAccounting => "<u val=\"singleAccounting\"/>",
        Underline::DoubleAccounting => "<u val=\"doubleAccounting\"/>",
    });
    s.push_str(match f.vert {
        VertAlign::Baseline => "",
        VertAlign::Superscript => "<vertAlign val=\"superscript\"/>",
        VertAlign::Subscript => "<vertAlign val=\"subscript\"/>",
    });
    let _ = write!(s, "<sz val=\"{}\"/>", num(f64::from(f.size)));
    // Automatic is the theme's first text colour, as cell fonts write it.
    match f.color {
        Color::Auto => s.push_str("<color theme=\"1\"/>"),
        c => {
            let _ = write!(s, "<color {}/>", crate::styles::color_attrs(&c));
        }
    }
    let _ = write!(s, "<rFont val=\"{}\"/><family val=\"{}\"/>", esc_attr(&f.name), f.family.unwrap_or(2));
    if let Some(charset) = f.charset {
        let _ = write!(s, "<charset val=\"{charset}\"/>");
    }
    if f.minor && f.name == minor_font {
        s.push_str("<scheme val=\"minor\"/>");
    }
    s.push_str("</rPr>");
}
