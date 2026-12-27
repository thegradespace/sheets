//! Small edits made in a chart's own XML: a new title, legend position or axis title is written
//! into the kept original part, so the fonts, fills and settings GridCraft doesn't hold stay.
//! Any other edit is written from the model.

use std::ops::Range;

use gridcraft_model::{Chart, LegendPos};
use quick_xml::Reader;
use quick_xml::events::Event;

use super::unplaced;
use crate::chart::{pick_axes, read_chart_with_budget, title_xml};
use crate::xml::{self, El, MAX_DEPTH, esc};

/// An element's place in the part. A series' content isn't listed: no edit reaches into it.
#[derive(Default)]
struct Node {
    name: String,
    /// The whole element, tags included.
    span: Range<usize>,
    /// Between its tags; empty for `<c:x/>`.
    inner: Range<usize>,
    val: Option<String>,
    kids: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }
    fn path(&self, names: &[&str]) -> Option<&Node> {
        names.iter().try_fold(self, |n, name| n.child(name))
    }
}

/// The element tree of `text`, with where each element stands.
fn tree(text: &str) -> Option<Node> {
    let mut r = Reader::from_str(text);
    let mut open: Vec<Node> = vec![Node::default()];
    // Depth inside a series.
    let mut skip = 0usize;
    loop {
        let from = usize::try_from(r.buffer_position()).ok()?;
        let event = r.read_event().ok()?;
        let to = usize::try_from(r.buffer_position()).ok()?;
        let node = |e: &quick_xml::events::BytesStart<'_>| {
            let val = e.try_get_attribute("val").ok().flatten().map(|a| String::from_utf8_lossy(&a.value).into_owned());
            let name = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
            Node { name, span: from..to, inner: to..to, val, kids: vec![] }
        };
        match event {
            Event::Start(_) if skip > 0 => skip += 1,
            Event::Start(e) => {
                let n = node(&e);
                if n.name == "ser" {
                    skip = 1;
                } else {
                    open.push(n);
                }
                if open.len() > MAX_DEPTH {
                    return None;
                }
            }
            Event::End(_) if skip > 0 => skip -= 1,
            Event::End(_) => {
                let mut n = open.pop()?;
                (n.span.end, n.inner.end) = (to, from);
                open.last_mut()?.kids.push(n);
            }
            Event::Empty(e) if skip == 0 => open.last_mut()?.kids.push(node(&e)),
            Event::Eof => break,
            _ => {}
        }
    }
    let mut root = open.pop().filter(|_| open.is_empty())?;
    root.kids.pop()
}

/// Replacements to make, applied together.
struct Edits<'a> {
    text: &'a str,
    list: Vec<(Range<usize>, String)>,
}

impl Edits<'_> {
    fn replace(&mut self, at: Range<usize>, with: String) {
        self.list.push((at, with));
    }
    /// Puts `xml` in `parent` after the last of `before` it holds, or first.
    fn insert_after(&mut self, parent: &Node, before: &[&str], xml: String) {
        let last = parent.kids.iter().rev().find(|k| before.contains(&k.name.as_str()));
        let at = last.map_or(parent.inner.start, |k| k.span.end);
        self.replace(at..at, xml);
    }
    fn apply(mut self) -> Option<String> {
        self.list.sort_by_key(|(r, _)| (r.start, r.end));
        let mut out = String::with_capacity(self.text.len() + 1024);
        let mut done = 0;
        for (r, with) in &self.list {
            out.push_str(self.text.get(done..r.start)?);
            out.push_str(with);
            done = r.end;
        }
        out.push_str(self.text.get(done..)?);
        Some(out)
    }
}

/// `old`, a `c:title`, saying `new` instead, with its font, place and fill kept.
fn retitled(text: &str, old: &Node, new: &str) -> Option<String> {
    let slice = |n: Option<&Node>| n.and_then(|n| text.get(n.span.clone())).unwrap_or("");
    let rich = old.path(&["tx", "rich"]);
    // A title showing a cell has its font beside the text.
    let source = rich.or_else(|| old.child("txPr"));
    let first = source.and_then(|s| s.child("p"));
    let body = slice(source.and_then(|s| s.child("bodyPr")));
    let (para, run) = (slice(first.and_then(|p| p.child("pPr"))), slice(first.and_then(|p| p.path(&["r", "rPr"]))));
    let mut x = String::from("<c:title><c:tx><c:rich>");
    x.push_str(if body.is_empty() { "<a:bodyPr/>" } else { body });
    x.push_str("<a:lstStyle/>");
    for line in new.split('\n') {
        x.push_str(&format!("<a:p>{para}<a:r>{run}<a:t>{}</a:t></a:r></a:p>", esc(line)));
    }
    x.push_str("</c:rich></c:tx>");
    for k in old.kids.iter().filter(|k| !matches!(k.name.as_str(), "tx" | "txPr")) {
        x.push_str(text.get(k.span.clone())?);
    }
    x.push_str("</c:title>");
    Some(x)
}

/// Sets, changes or removes the title of `parent`. `before`: what stands ahead of a title there.
fn set_title(edits: &mut Edits<'_>, parent: &Node, before: &[&str], new: Option<&str>) -> Option<()> {
    match (parent.child("title"), new) {
        (Some(old), Some(t)) => edits.replace(old.span.clone(), retitled(edits.text, old, t)?),
        (Some(old), None) => edits.replace(old.span.clone(), String::new()),
        (None, Some(t)) => edits.insert_after(parent, before, title_xml(t)),
        (None, None) => {}
    }
    Some(())
}

/// Chart part `data`, read as `was`, edited to be `now`. `None` when `now` differs in more than
/// its titles and legend, or the part is written in a way this doesn't edit.
pub(super) fn edited(data: &[u8], was: &Chart, now: &Chart) -> Option<Vec<u8>> {
    let now = unplaced(now);
    let same = Chart { title: was.title.clone(), legend: was.legend, x_title: was.x_title.clone(), y_title: was.y_title.clone(), ..now.clone() };
    if same != *was {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    let root = tree(text)?;
    // New elements are written with the usual prefixes, which must mean the usual things.
    let head = text.get(root.span.start..root.inner.start)?;
    let usual = head.starts_with("<c:chartSpace")
        && head.contains("xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"")
        && head.contains("xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"");
    let chart = root.child("chart").filter(|_| usual)?;
    let plot = chart.child("plotArea")?;
    let mut edits = Edits { text, list: vec![] };
    if now.title != was.title {
        let shown = now.title.as_deref().filter(|t| !t.is_empty());
        set_title(&mut edits, chart, &[], shown)?;
        // No title at all is one turned off; without this mark Excel names a lone series.
        let off = format!("<c:autoTitleDeleted val=\"{}\"/>", u8::from(now.title.is_some() && shown.is_none()));
        match chart.child("autoTitleDeleted") {
            Some(n) => edits.replace(n.span.clone(), off),
            // Both go to the head of the chart: one insertion, in order.
            None if chart.child("title").is_none() && shown.is_some() => edits.list.last_mut()?.1.push_str(&off),
            None => edits.insert_after(chart, &["title"], off),
        }
    }
    if now.legend != was.legend {
        let place = match now.legend {
            LegendPos::None => None,
            LegendPos::Bottom => Some("b"),
            LegendPos::Top => Some("t"),
            LegendPos::Left => Some("l"),
            LegendPos::Right => Some("r"),
        };
        match (chart.child("legend"), place) {
            (Some(old), Some(p)) => {
                let pos = format!("<c:legendPos val=\"{p}\"/>");
                match old.child("legendPos") {
                    Some(n) => edits.replace(n.span.clone(), pos),
                    None => edits.insert_after(old, &[], pos),
                }
                // A legend dragged somewhere would stay there.
                if let Some(l) = old.child("layout") {
                    edits.replace(l.span.clone(), String::new());
                }
            }
            (Some(old), None) => edits.replace(old.span.clone(), String::new()),
            (None, Some(p)) => {
                edits.insert_after(chart, &["plotArea"], format!("<c:legend><c:legendPos val=\"{p}\"/><c:overlay val=\"0\"/></c:legend>"));
            }
            (None, None) => {}
        }
    }
    let parsed = xml::parse(data).ok()?;
    let axes = pick_axes(parsed.path(&["chart", "plotArea"]));
    for (axis, old, new) in [(axes.x, &was.x_title, &now.x_title), (axes.y, &was.y_title, &now.y_title)] {
        if old == new {
            continue;
        }
        let id = axis.and_then(|a: &El| a.child_val("axId"))?;
        let node = plot.kids.iter().find(|k| k.name.ends_with("Ax") && k.child("axId").and_then(|a| a.val.as_deref()) == Some(id))?;
        let before = ["axId", "scaling", "delete", "axPos", "majorGridlines", "minorGridlines"];
        set_title(&mut edits, node, &before, new.as_deref())?;
    }
    let out = edits.apply()?;
    // What was written must read back as the chart asked for.
    let mut budget = crate::chart::ChartReadBudget::new();
    let (back, _) = read_chart_with_budget(&xml::parse(out.as_bytes()).ok()?, &mut budget)?;
    let agrees = (&back.title, back.legend, &back.x_title, &back.y_title) == (&now.title, now.legend, &now.x_title, &now.y_title);
    agrees.then(|| out.into_bytes())
}
