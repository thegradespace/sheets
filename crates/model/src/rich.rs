//! Text whose parts have their own fonts (Excel's rich text): one word in green, a bold name.

use serde::{Deserialize, Serialize};

use crate::style::Font;

/// The formatting inside one text, as the file gave it.
///
/// It is kept beside the text it formats and only used while the two still agree, so typing
/// something else over the text never leaves the old formatting on the wrong words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RichText {
    /// The whole text, runs joined.
    text: String,
    /// The font of the cell when the runs were read. What has changed in the cell's font since
    /// then applies to every run, as formatting a whole cell does.
    base: Font,
    runs: Vec<Run>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Run {
    /// Length in bytes of `text`.
    len: usize,
    /// `None`: the cell's own font.
    font: Option<Font>,
}

impl RichText {
    /// `runs` in order, on a cell whose font is `base`.
    pub fn new(base: Font, runs: Vec<(String, Option<Font>)>) -> RichText {
        let mut text = String::new();
        let runs = runs
            .into_iter()
            .filter(|(t, _)| !t.is_empty())
            .map(|(t, font)| {
                text.push_str(&t);
                Run { len: t.len(), font }
            })
            .collect();
        RichText { text, base, runs }
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Whether any part has a font of its own.
    pub fn is_formatted(&self) -> bool {
        self.runs.iter().any(|r| r.font.is_some())
    }
    /// Each part of the text with its font, `None` where it follows the cell. `current` is the
    /// cell's font now.
    pub fn parts<'a>(&'a self, current: &Font) -> Vec<(&'a str, Option<Font>)> {
        let mut rest = self.text.as_str();
        let mut out = Vec::with_capacity(self.runs.len());
        for run in &self.runs {
            // The lengths can come from a damaged JSON workbook.
            let Some((part, after)) = rest.split_at_checked(run.len) else { break };
            rest = after;
            out.push((part, run.font.as_ref().map(|f| restyled(f, &self.base, current))));
        }
        if !rest.is_empty() {
            out.push((rest, None));
        }
        out
    }
    /// The bytes this holds, for the undo history's size.
    pub fn size(&self) -> usize {
        std::mem::size_of::<RichText>() + self.text.len() + self.runs.len() * std::mem::size_of::<Run>()
    }
}

/// `run` with whatever `now` has that `base` did not.
fn restyled(run: &Font, base: &Font, now: &Font) -> Font {
    let mut f = run.clone();
    if now == base {
        return f;
    }
    if now.name != base.name {
        f.name.clone_from(&now.name);
        f.charset = now.charset;
        f.family = now.family;
        f.minor = now.minor;
    }
    if now.size != base.size {
        f.size = now.size;
    }
    if now.bold != base.bold {
        f.bold = now.bold;
    }
    if now.italic != base.italic {
        f.italic = now.italic;
    }
    if now.underline != base.underline {
        f.underline = now.underline;
    }
    if now.strike != base.strike {
        f.strike = now.strike;
    }
    if now.color != base.color {
        f.color = now.color;
    }
    if now.vert != base.vert {
        f.vert = now.vert;
    }
    if now.outline != base.outline {
        f.outline = now.outline;
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Color;

    #[test]
    fn formatting_the_cell_reaches_every_part_and_leaves_the_rest_alone() {
        let base = Font::default();
        let green = Font { color: Color::rgb(0, 128, 0), bold: true, ..Font::default() };
        let rich = RichText::new(base.clone(), vec![("The ".into(), None), ("word".into(), Some(green.clone()))]);
        assert_eq!(rich.text(), "The word");
        assert_eq!(rich.parts(&base), vec![("The ", None), ("word", Some(green.clone()))]);
        let bigger = Font { size: 20.0, ..base };
        let json: RichText = serde_json::from_str(&serde_json::to_string(&rich).unwrap()).unwrap();
        assert_eq!(json, rich);
        assert_eq!(rich.parts(&bigger), vec![("The ", None), ("word", Some(Font { size: 20.0, ..green }))]);
    }

    #[test]
    fn damaged_lengths_lose_formatting_and_not_text() {
        let mut rich = RichText::new(Font::default(), vec![("né".into(), Some(Font::default())), ("e".into(), None)]);
        rich.runs[0].len = 2; // inside the é
        assert_eq!(rich.parts(&Font::default()), vec![("née", None)]);
    }
}
