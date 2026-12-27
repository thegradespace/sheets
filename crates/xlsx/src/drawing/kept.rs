//! Shapes kept as the file they came from has them ([`ShapeSource`]): groups, and what the model
//! doesn't hold of a single shape (its geometry, gradients, links, macros, mixed text formatting).
//!
//! An untouched shape is written back from its own XML at its present place. A shape whose fill,
//! outline, text or turn changed gets only those parts replaced.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_xml::{El as CraftEl, Node};
use gridcraft_core::CellRef;
use gridcraft_model::{GroupItem, PictureSource, PreservedRel, ShapeSource, Workbook};

use super::{
    Anchor, Color, CraftAnchor, CraftPlacement, El, Image, Shape, ShapeFormat, ShapeKind, Theme, body_text, from_craft_el, parse_craft_fragment,
    read_shape, rotation, write_plain_shape,
};
use crate::write::Out;

/// The most shapes drawn of one group.
const MAX_ITEMS: usize = 5_000;
const MAX_GROUP_DEPTH: usize = 32;

fn limits() -> craft_xml::Limits {
    craft_xml::Limits {
        max_input: crate::package::MAX_PART as usize,
        max_depth: crate::xml::MAX_DEPTH,
        max_nodes: crate::xml::MAX_XML_NODES,
        ..craft_xml::Limits::DEFAULT
    }
}

fn to_text(e: &CraftEl) -> String {
    let mut e = e.clone();
    craft_xlsx::ns::declare(&mut e);
    // The object's own namespaces have prefixes; the main SpreadsheetML one is not used.
    e.attrs.retain(|(k, _)| k != "xmlns");
    e.to_xml()
}

fn from_text(xml: &str) -> Option<CraftEl> {
    craft_xml::Options::canonical(&craft_xlsx::ns::CANONICAL).with_limits(limits()).parse(xml.as_bytes()).ok()
}

/// Whether an object is the hidden stand-in Excel writes in the drawing for a form control. The
/// control itself is in the sheet's `<controls>` and VML drawing.
pub(super) fn stands_in_for_control(e: &CraftEl) -> bool {
    e.find("a14:compatExt").is_some_and(|c| c.attr("spid").is_some_and(|s| s.starts_with("_x0000_s")))
}

/// Where a group's children are: the frame they fill, in fractions of the outermost group, and
/// the coordinates it has inside.
#[derive(Clone, Copy)]
struct Space {
    rect: [f64; 4],
    off: [f64; 2],
    ext: [f64; 2],
}

impl Space {
    fn place(&self, off: [f64; 2], ext: [f64; 2]) -> [f64; 4] {
        let [x, y, w, h] = self.rect;
        let k = |i: usize, size: f64| if self.ext[i] > 0.0 { size / self.ext[i] } else { 0.0 };
        let (kx, ky) = (k(0, w), k(1, h));
        [x + (off[0] - self.off[0]) * kx, y + (off[1] - self.off[1]) * ky, ext[0] * kx, ext[1] * ky]
    }
}

fn pair(e: Option<&El>, a: &str, b: &str) -> [f64; 2] {
    let v = |k: &str| e.and_then(|e| e.attr_f64(k)).filter(|v| v.is_finite()).unwrap_or(0.0);
    [v(a), v(b)]
}

/// The shapes of a group, nested groups included. `size` is the group's, in pixels.
fn items(group: &El, size: (f32, f32)) -> Vec<GroupItem> {
    let mut out = vec![];
    collect(group, None, size, 0, &mut out);
    out
}

fn collect(group: &El, parent: Option<Space>, size: (f32, f32), depth: usize, out: &mut Vec<GroupItem>) {
    if depth > MAX_GROUP_DEPTH {
        return;
    }
    let x = group.path(&["grpSpPr", "xfrm"]);
    let at = |n: &str| x.and_then(|x| x.child(n));
    let rect = match parent {
        Some(p) => p.place(pair(at("off"), "x", "y"), pair(at("ext"), "cx", "cy")),
        None => [0.0, 0.0, 1.0, 1.0],
    };
    let space = Space { rect, off: pair(at("chOff"), "x", "y"), ext: pair(at("chExt"), "cx", "cy") };
    for c in &group.children {
        if out.len() >= MAX_ITEMS {
            return;
        }
        match c.name.as_str() {
            "grpSp" => collect(c, Some(space), size, depth + 1, out),
            "sp" | "cxnSp" => {
                if hidden(c) {
                    continue;
                }
                let x = c.path(&["spPr", "xfrm"]);
                let r = space.place(pair(x.and_then(|x| x.child("off")), "x", "y"), pair(x.and_then(|x| x.child("ext")), "cx", "cy"));
                let anchor = Anchor { width: r[2] as f32 * size.0, height: r[3] as f32 * size.1, ..Default::default() };
                if let Some(shape) = read_shape(c, anchor) {
                    out.push(GroupItem { rect: r.map(|v| v as f32), shape });
                }
            }
            _ => {}
        }
    }
}

fn hidden(e: &El) -> bool {
    e.children.iter().filter(|c| c.name.starts_with("nv")).filter_map(|c| c.child("cNvPr")).any(|c| c.flag("hidden", false))
}

/// A group as one object; its picture and chart parts are not drawn, only kept.
pub(super) fn read_group(obj: &El, anchor: Anchor) -> (Shape, Vec<GroupItem>) {
    let shape = Shape {
        id: 0,
        kind: ShapeKind::Group,
        anchor,
        fill: Color::Auto,
        line: Color::Auto,
        text: String::new(),
        format: ShapeFormat { no_line: true, ..Default::default() },
        rotation: rotation(obj.path(&["grpSpPr", "xfrm"])),
        math: Default::default(),
        source: None,
    };
    (shape, items(obj, (anchor.width, anchor.height)))
}

/// The kinds written from the model alone: GridCraft holds all of them.
fn from_model(kind: ShapeKind) -> bool {
    matches!(kind, ShapeKind::Equation | ShapeKind::Ink | ShapeKind::Icon)
}

/// Gives a shape just read its source. Its relationships are filled in by
/// [`crate::passthrough::KeptReader::shapes`].
pub(super) fn attach(shape: &mut Shape, object: &CraftEl, client: Option<&CraftEl>, obj: &El, items: Vec<GroupItem>) {
    if from_model(shape.kind) {
        return;
    }
    let is_hidden = hidden(obj);
    let source = ShapeSource {
        xml: to_text(object),
        client: client.map(to_text),
        hidden: is_hidden,
        shape: shape.unplaced(),
        size: (shape.anchor.width, shape.anchor.height),
        rels: vec![],
        parts: vec![],
        items,
    };
    shape.source = Some(Arc::new(source));
}

/// Gives a picture just read its source.
pub(super) fn attach_picture(image: &mut Image, object: &CraftEl, client: Option<&CraftEl>, obj: &El) {
    // Text stands for the picture's description, to tell an edited one.
    let shape = Shape {
        id: 0,
        kind: ShapeKind::Rectangle,
        anchor: Anchor::default(),
        fill: Color::Auto,
        line: Color::Auto,
        text: image.alt.clone(),
        format: ShapeFormat::default(),
        rotation: rotation(obj.path(&["spPr", "xfrm"])),
        math: Default::default(),
        source: None,
    };
    let cut = |k: &str| {
        let v = obj.path(&["blipFill", "srcRect"]).and_then(|r| r.attr_f64(k)).filter(|v| v.is_finite()).unwrap_or(0.0);
        // Below zero the picture is shrunk inside its frame, which isn't drawn.
        (v / 100_000.0).clamp(0.0, 1.0) as f32
    };
    let object = ShapeSource {
        xml: to_text(object),
        client: client.map(to_text),
        hidden: hidden(obj),
        shape,
        size: (image.anchor.width, image.anchor.height),
        rels: vec![],
        parts: vec![],
        items: vec![],
    };
    image.source = Some(Arc::new(PictureSource { object, data: image.data.clone(), crop: [cut("l"), cut("t"), cut("r"), cut("b")] }));
}

/// The relationship of the picture itself in a picture's XML: its part is `Image::data`, written
/// with the other pictures, so it isn't kept twice.
pub(crate) fn picture_rel(xml: &str) -> Option<String> {
    from_text(xml)?.path(&["xdr:blipFill", "a:blip"])?.attr("r:embed").map(str::to_string)
}

/// A kept picture ready to write; `embed` is the relationship to its picture part.
pub fn picture(img: &Image, embed: &str, rels: &mut crate::write::Rels, out: &mut Out) -> Option<Kept> {
    let src = &img.kept()?.object;
    let mut e = from_text(&src.xml)?;
    if e.name != "xdr:pic" {
        return None;
    }
    let was = picture_rel(&src.xml)?;
    if img.alt != src.shape.text {
        e.child_mut("xdr:nvPicPr")?.child_mut("xdr:cNvPr")?.set_attr("descr", &img.alt);
    }
    scale(&mut e, &img.anchor, src, src.shape.rotation)?;
    let mut ids = crate::passthrough::write_shape_parts(src, rels, out);
    ids.insert(was, embed.to_string());
    Some(Kept { object: renamed(&e, &ids)?, client: src.client.as_deref().and_then(from_text) })
}

/// The relationship ids an object's XML uses.
pub(crate) fn rel_ids(xml: &str) -> HashSet<String> {
    fn walk(e: &CraftEl, out: &mut HashSet<String>) {
        out.extend(e.attrs.iter().filter(|(k, v)| k.starts_with("r:") && !v.is_empty()).map(|(_, v)| v.clone()));
        e.elements().for_each(|c| walk(c, out));
    }
    let mut out = HashSet::new();
    if let Some(e) = from_text(xml) {
        walk(&e, &mut out);
    }
    out
}

/// The object without what refers to the relationships `lost`: a whole picture or chart inside a
/// group, else only the element (a link, a picture fill). `None` when nothing is left.
pub(crate) fn without_rels(xml: &str, lost: &HashSet<String>) -> Option<String> {
    fn names(e: &CraftEl, lost: &HashSet<String>) -> bool {
        e.attrs.iter().any(|(k, v)| k.starts_with("r:") && lost.contains(v))
    }
    fn reaches(e: &CraftEl, lost: &HashSet<String>) -> bool {
        names(e, lost) || e.elements().any(|c| reaches(c, lost))
    }
    fn prune(e: &mut CraftEl, lost: &HashSet<String>) {
        e.children.retain(|n| match n {
            Node::El(c) if matches!(c.name.as_str(), "xdr:pic" | "xdr:graphicFrame" | "xdr:contentPart" | "a:blipFill") => !reaches(c, lost),
            Node::El(c) => !names(c, lost),
            _ => true,
        });
        e.elements_mut().for_each(|c| prune(c, lost));
    }
    let mut e = from_text(xml)?;
    if names(&e, lost) {
        return None;
    }
    prune(&mut e, lost);
    Some(to_text(&e))
}

// ---------------------------------------------------------------- writing

fn properties(e: &mut CraftEl) -> Option<&mut CraftEl> {
    let name = if e.name == "xdr:grpSp" { "xdr:grpSpPr" } else { "xdr:spPr" };
    e.child_mut(name)
}

const FILLS: &[&str] = &["a:noFill", "a:solidFill", "a:gradFill", "a:blipFill", "a:pattFill", "a:grpFill"];

/// Replaces the children of `to` named in `names` with those of `from`, at `before` the first
/// child named in `later`.
fn swap(to: &mut CraftEl, from: &CraftEl, names: &[&str], later: &[&str]) {
    to.children.retain(|n| !matches!(n, Node::El(c) if names.contains(&c.name.as_str())));
    let at = to.children.iter().position(|n| matches!(n, Node::El(c) if later.contains(&c.name.as_str()))).unwrap_or(to.children.len());
    let new: Vec<Node> = from.elements().filter(|c| names.contains(&c.name.as_str())).cloned().map(Node::El).collect();
    to.children.splice(at..at, new);
}

const AFTER_FILL: &[&str] = &["a:ln", "a:effectLst", "a:effectDag", "a:scene3d", "a:sp3d", "a:extLst"];

/// The kept object with the shape's edits. `None` when it can't take them: the shape is then
/// written from the model.
fn edited(sh: &Shape, src: &ShapeSource, theme: &Theme) -> Option<CraftEl> {
    let mut e = from_text(&src.xml)?;
    let was = &src.shape;
    if sh.kind != was.kind {
        return None;
    }
    if sh.kind != ShapeKind::Group && sh.unplaced() != *was {
        let mut xml = String::new();
        write_plain_shape(&mut xml, sh, 2, theme);
        let plain = parse_craft_fragment(&xml)?;
        let from = plain.child("xdr:spPr")?;
        let props = properties(&mut e)?;
        if sh.fill != was.fill {
            swap(props, from, FILLS, AFTER_FILL);
            if !props.elements().any(|c| FILLS.contains(&c.name.as_str())) {
                let mut none = CraftEl::new("a:spPr");
                none.push(CraftEl::new("a:noFill"));
                swap(props, &none, FILLS, AFTER_FILL);
            }
        }
        if sh.line != was.line || sh.format.no_line != was.format.no_line {
            let width = props.child("a:ln").and_then(|l| l.attr("w")).map(str::to_string);
            swap(props, from, &["a:ln"], AFTER_FILL.get(1..)?);
            if let (Some(w), Some(l)) = (width, props.child_mut("a:ln")) {
                l.set_attr("w", w);
            }
        }
        let text_only = |s: &Shape| ShapeFormat { no_line: false, ..s.format.clone() };
        if sh.text != was.text || text_only(sh) != text_only(was) {
            if e.name != "xdr:sp" {
                return None;
            }
            // The text is no longer a cell's.
            e.set_attr("textlink", "");
            swap(&mut e, &plain, &["xdr:txBody"], &["xdr:extLst"]);
        }
    }
    scale(&mut e, &sh.anchor, src, sh.rotation)?;
    Some(e)
}

/// Gives the object's own frame the size and turn it has now.
fn scale(e: &mut CraftEl, anchor: &Anchor, src: &ShapeSource, rotation: f32) -> Option<()> {
    let was = src.shape.rotation;
    let ratio = |new: f32, old: f32| if old > 0.0 && (new - old).abs() > 0.5 { f64::from(new) / f64::from(old) } else { 1.0 };
    let (mut kx, mut ky) = (ratio(anchor.width, src.size.0), ratio(anchor.height, src.size.1));
    // The frame of a shape on its side is the unturned one's.
    if (45.0..135.0).contains(&(was % 180.0)) {
        std::mem::swap(&mut kx, &mut ky);
    }
    if rotation == was && kx == 1.0 && ky == 1.0 {
        return Some(());
    }
    let x = properties(e)?.child_mut("a:xfrm")?;
    if rotation != was {
        x.set_attr("rot", (f64::from(rotation.rem_euclid(360.0)) * 60000.0).round() as i64);
    }
    if let Some(ext) = x.child_mut("a:ext") {
        for (k, by) in [("cx", kx), ("cy", ky)] {
            let v = ext.attr_f64(k).unwrap_or(0.0) * by;
            ext.set_attr(k, v.round() as i64);
        }
    }
    Some(())
}

/// Whether the cell a shape shows (`textlink="Sheet1!$A$1"`) still holds the shape's text. The
/// reference isn't adjusted to inserted or deleted cells, so one that moved is dropped, and the
/// shape keeps its text. A name or formula is left as it is.
fn link_holds(wb: &Workbook, link: &str, text: &str) -> bool {
    let Some((name, cell)) = link.trim_start_matches('=').rsplit_once('!') else { return true };
    let Some(at) = CellRef::parse(&cell.replace('$', "")) else { return true };
    let name = name.trim_matches('\'').replace("''", "'");
    let Some(sheet) = wb.sheets.iter().find(|s| s.name.eq_ignore_ascii_case(&name)) else { return false };
    let value = sheet.value(at);
    match value.as_text() {
        Some(t) => t.trim() == text.trim(),
        None => value.is_empty() == text.trim().is_empty(),
    }
}

fn check_links(wb: &Workbook, e: &mut CraftEl) {
    if let Some(link) = e.attr("textlink").filter(|l| !l.is_empty()).map(str::to_string) {
        let text = from_craft_el(e).child("txBody").map(body_text).unwrap_or_default();
        if !link_holds(wb, &link, &text) {
            e.set_attr("textlink", "");
        }
    }
    e.elements_mut().filter(|c| matches!(c.name.as_str(), "xdr:sp" | "xdr:grpSp")).for_each(|c| check_links(wb, c));
}

/// A kept object ready to write, with its relationships in `rels`.
pub fn object(wb: &Workbook, sh: &Shape, rels: &mut crate::write::Rels, out: &mut Out) -> Option<Kept> {
    let src = sh.source.as_deref()?;
    let mut e = edited(sh, src, &wb.theme)?;
    check_links(wb, &mut e);
    let ids = crate::passthrough::write_shape_parts(src, rels, out);
    Some(Kept { object: renamed(&e, &ids)?, client: src.client.as_deref().and_then(from_text) })
}

pub struct Kept {
    object: CraftEl,
    client: Option<CraftEl>,
}

/// The object with its relationships' new ids; without what refers to one that wasn't written.
fn renamed(e: &CraftEl, ids: &HashMap<String, String>) -> Option<CraftEl> {
    fn walk(e: &mut CraftEl, ids: &HashMap<String, String>) {
        for (k, v) in &mut e.attrs {
            if k.starts_with("r:")
                && let Some(new) = ids.get(v)
            {
                *v = new.clone();
            }
        }
        e.elements_mut().for_each(|c| walk(c, ids));
    }
    let xml = to_text(e);
    let lost: HashSet<String> = rel_ids(&xml).into_iter().filter(|id| !ids.contains_key(id)).collect();
    let mut e = if lost.is_empty() { from_text(&xml)? } else { from_text(&without_rels(&xml, &lost)?)? };
    walk(&mut e, ids);
    Some(e)
}

fn each_id(e: &mut CraftEl, f: &mut dyn FnMut(&mut CraftEl)) {
    if matches!(e.name.as_str(), "xdr:cNvPr" | "a:stCxn" | "a:endCxn") {
        f(e);
    }
    e.elements_mut().for_each(|c| each_id(c, f));
}

/// Gives the kept objects ids no two of them share (a copied shape brings its original's), and
/// returns the first id free for the others.
pub(super) fn settle_ids<'a>(kept: impl Iterator<Item = &'a mut Kept>) -> usize {
    let mut kept: Vec<&mut Kept> = kept.collect();
    let id_of = |e: &CraftEl| e.attr("id").and_then(|v| v.trim().parse::<u32>().ok()).filter(|v| *v < i32::MAX as u32 / 2);
    let mut top = 1u32;
    for k in &mut kept {
        each_id(&mut k.object, &mut |e| top = top.max(id_of(e).unwrap_or(0)));
    }
    let mut used: HashSet<u32> = HashSet::new();
    for k in &mut kept {
        let mut new: HashMap<String, u32> = HashMap::new();
        each_id(&mut k.object, &mut |e| {
            if e.name != "xdr:cNvPr" {
                return;
            }
            let old = e.attr("id").unwrap_or("").to_string();
            let id = match id_of(e).filter(|v| *v > 0 && !used.contains(v)) {
                Some(id) => id,
                None => {
                    top += 1;
                    new.insert(old, top);
                    e.set_attr("id", top);
                    top
                }
            };
            used.insert(id);
        });
        if !new.is_empty() {
            each_id(&mut k.object, &mut |e| {
                if e.name != "xdr:cNvPr"
                    && let Some(id) = e.attr("id").and_then(|v| new.get(v)).copied()
                {
                    e.set_attr("id", id);
                }
            });
        }
    }
    top as usize + 1
}

pub(super) fn anchor(placement: CraftPlacement, k: &Kept) -> CraftAnchor {
    let mut object = k.object.clone();
    // The drawing's root declares them.
    object.attrs.retain(|(n, _)| n != "xmlns" && !n.starts_with("xmlns:"));
    let client_data = k.client.clone().map(|mut c| {
        c.attrs.retain(|(n, _)| n != "xmlns" && !n.starts_with("xmlns:"));
        c
    });
    CraftAnchor { placement, object, client_data }
}

/// The relationships of `xml` among those of its drawing.
pub(crate) fn used_rels(xml: &str, all: &[PreservedRel]) -> Vec<PreservedRel> {
    let ids = rel_ids(xml);
    all.iter().filter(|r| ids.contains(&r.id)).cloned().collect()
}
