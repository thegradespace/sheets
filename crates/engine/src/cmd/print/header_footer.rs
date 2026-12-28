use super::layout::SheetLayout;
use super::{Font, Page, Value, Workbook};

/// Side margin of headers and footers, in points, when Align with Page Margins is off.
pub(super) const HF_FIXED_SIDE_MARGIN: f32 = 0.7 * 72.0;

// ---------------------------------------------------------------- header / footer

/// Values for header/footer codes.
#[derive(Clone, Debug, Default)]
pub struct HfContext {
    pub page: usize,
    pub pages: usize,
    pub sheet: String,
    pub file: String,
    pub path: String,
    pub date: String,
    pub time: String,
}

/// Today's date and the current time as headers and footers show them (`&D`, `&T`).
pub fn hf_date_time(wb: &Workbook) -> (String, String) {
    let now = gridcraft_core::date::serial_in_system(wb.date_system, gridcraft_calc::now_serial());
    let date = crate::display::format(&Value::Number(now.floor()), "m/d/yyyy", wb).text;
    let time = crate::display::format(&Value::Number(now), wb.region().short_time, wb).text;
    (date, time)
}

/// Header/footer codes and the field names the Page Layout view shows for them while editing.
pub const HF_FIELDS: [(char, &str); 8] = [
    ('P', "&[Page]"),
    ('N', "&[Pages]"),
    ('D', "&[Date]"),
    ('T', "&[Time]"),
    ('Z', "&[Path]"),
    ('F', "&[File]"),
    ('A', "&[Tab]"),
    ('G', "&[Picture]"),
];

/// Splits a header/footer string into its raw left, centre and right sections (codes kept).
/// Text before the first `&L`/`&C`/`&R` belongs to the centre, as when printing.
pub fn split_header_footer(spec: &str) -> [String; 3] {
    let mut out: [String; 3] = Default::default();
    let mut cur = 1usize;
    let chars: Vec<char> = spec.chars().take(10_000).collect();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        let next = chars.get(i + 1).copied();
        let sec = cur.min(2);
        match (c, next) {
            ('&', Some('L' | 'l')) => cur = 0,
            ('&', Some('C' | 'c')) => cur = 1,
            ('&', Some('R' | 'r')) => cur = 2,
            ('&', Some('"')) => {
                // &"Font,Style" is kept whole.
                let end = chars[i + 2..].iter().position(|ch| *ch == '"').map_or(chars.len(), |p| i + 3 + p);
                out[sec].extend(&chars[i..end.min(chars.len())]);
                i = end;
                continue;
            }
            ('&', Some(n)) => {
                out[sec].push('&');
                out[sec].push(n);
            }
            ('&', None) => {}
            (ch, _) => {
                out[sec].push(ch);
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    out
}

/// Joins raw left, centre and right sections into one header/footer string.
pub fn join_header_footer(sections: &[String; 3]) -> String {
    let mut s = String::new();
    for (code, text) in ["&L", "&C", "&R"].iter().zip(sections) {
        if !text.is_empty() {
            s.push_str(code);
            s.push_str(text);
        }
    }
    s
}

/// A raw section as the user edits it: `&P` shows as `&[Page]`, `&N` as `&[Pages]`, and so on.
pub fn codes_to_fields(raw: &str) -> String {
    let mut out = String::new();
    let mut it = raw.chars().peekable();
    while let Some(c) = it.next() {
        if c != '&' {
            out.push(c);
            continue;
        }
        // A dangling `&` at the end is dropped (printing ignores it too).
        if let Some(n) = it.next() {
            match HF_FIELDS.iter().find(|(code, _)| *code == n.to_ascii_uppercase()) {
                Some((_, field)) => out.push_str(field),
                None => {
                    out.push('&');
                    out.push(n);
                }
            }
        }
    }
    out
}

/// The inverse of [`codes_to_fields`]: field names become codes again; a dangling `&` at the end
/// becomes a literal ampersand so it can't swallow the next section's code.
pub fn fields_to_codes(text: &str) -> String {
    let chars: Vec<char> = text.chars().take(10_000).collect();
    let mut out = String::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        if c != '&' {
            out.push(c);
            i += 1;
            continue;
        }
        if chars.get(i + 1) == Some(&'&') {
            out.push_str("&&");
            i += 2;
            continue;
        }
        let rest: String = chars[i..].iter().take(12).collect();
        if let Some((code, field)) = HF_FIELDS.iter().find(|(_, f)| rest.starts_with(f)) {
            out.push('&');
            out.push(*code);
            i += field.chars().count();
            continue;
        }
        if i + 1 == chars.len() {
            out.push_str("&&");
        } else {
            out.push('&');
        }
        i += 1;
    }
    out
}

/// One header/footer section: its text, and that text in the pieces its codes format.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HfSection {
    pub text: String,
    /// The look after the section's last code.
    pub bold: bool,
    pub italic: bool,
    pub size: Option<f32>,
    pub color: Option<[u8; 3]>,
    /// The text in order, each piece with the look its codes gave it.
    pub runs: Vec<HfRun>,
}

/// A piece of a header/footer section with one look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HfRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub size: Option<f32>,
    pub color: Option<[u8; 3]>,
}

impl HfRun {
    /// Its text size in points before any scaling.
    pub fn points(&self) -> f32 {
        self.size.unwrap_or(10.0).clamp(1.0, 72.0)
    }
}

impl HfSection {
    /// Appends `s` in the section's current look.
    fn push(&mut self, s: &str) {
        if s.is_empty() || self.text.len().saturating_add(s.len()) > MAX_SECTION_BYTES {
            return;
        }
        self.text.push_str(s);
        let (bold, italic, size, color) = (self.bold, self.italic, self.size, self.color);
        match self.runs.last_mut() {
            Some(run) if (run.bold, run.italic, run.size, run.color) == (bold, italic, size, color) => run.text.push_str(s),
            _ => self.runs.push(HfRun { text: s.to_string(), bold, italic, size, color }),
        }
    }

    /// The section line by line (at most 20): each line's pieces, and the points its tallest one is. An empty line is as
    /// tall as the piece it is in.
    pub fn lines(&self) -> Vec<(Vec<HfRun>, f32)> {
        let mut lines: Vec<(Vec<HfRun>, f32)> = vec![(Vec::new(), 0.0)];
        for run in &self.runs {
            for (i, part) in run.text.split('\n').enumerate() {
                if i > 0 {
                    lines.push((Vec::new(), 0.0));
                }
                let Some(line) = lines.last_mut() else { continue };
                if !part.is_empty() {
                    line.0.push(HfRun { text: part.to_string(), ..run.clone() });
                    line.1 = line.1.max(run.points());
                } else if line.0.is_empty() {
                    line.1 = run.points();
                }
            }
        }
        lines.truncate(20);
        lines
    }
}

/// Most bytes one section's expanded text may hold. A code like `&A` adds the whole sheet name
/// (or file path) each time it appears, and a JSON workbook's names have no length limit.
const MAX_SECTION_BYTES: usize = 64 * 1024;

/// Expands a header/footer string into its left, centre and right sections.
pub fn expand_header_footer(spec: &str, cx: &HfContext) -> [HfSection; 3] {
    let mut out: [HfSection; 3] = Default::default();
    let mut cur = 1usize;
    let chars: Vec<char> = spec.chars().take(10_000).collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '&' {
            // A line ends with a line feed, a carriage return (sensitivity labels write those) or both.
            let ends = c == '\r';
            if let Some(s) = out.get_mut(cur) {
                s.push((if ends { '\n' } else { c }).encode_utf8(&mut [0; 4]));
            }
            i += 1 + usize::from(ends && chars.get(i + 1) == Some(&'\n'));
            continue;
        }
        let Some(&code) = chars.get(i + 1) else { break };
        i += 2;
        let sec = &mut out[cur.min(2)];
        match code {
            'L' | 'l' => cur = 0,
            'C' | 'c' => cur = 1,
            'R' | 'r' => cur = 2,
            'P' | 'p' => {
                // &P, &P+n, &P-n
                let mut n = cx.page as i64;
                if let Some(&sign) = chars.get(i)
                    && (sign == '+' || sign == '-')
                {
                    let digits: String = chars[i + 1..].iter().take_while(|d| d.is_ascii_digit()).take(6).collect();
                    if let Ok(d) = digits.parse::<i64>() {
                        n = if sign == '+' { n + d } else { n - d };
                        i += 1 + digits.len();
                    }
                }
                sec.push(&n.to_string());
            }
            'N' | 'n' => sec.push(&cx.pages.to_string()),
            'D' | 'd' => sec.push(&cx.date),
            'T' | 't' => sec.push(&cx.time),
            'A' | 'a' => sec.push(&cx.sheet),
            'F' | 'f' => sec.push(&cx.file),
            'Z' | 'z' => sec.push(&cx.path),
            '&' => sec.push("&"),
            'B' | 'b' => sec.bold = !sec.bold,
            'I' | 'i' => sec.italic = !sec.italic,
            '"' => {
                // &"Font,Style": skip the font name; honour Bold/Italic in the style.
                let rest: String = chars[i..].iter().take_while(|c| **c != '"').collect();
                let lower = rest.to_ascii_lowercase();
                if lower.contains("bold") {
                    sec.bold = true;
                }
                if lower.contains("italic") || lower.contains("oblique") {
                    sec.italic = true;
                }
                i += rest.chars().count() + 1;
            }
            d if d.is_ascii_digit() => {
                let digits: String = std::iter::once(d).chain(chars[i..].iter().copied().take_while(char::is_ascii_digit)).take(3).collect();
                i += digits.len() - 1;
                if let Ok(v) = digits.parse::<f32>() {
                    sec.size = Some(v.clamp(1.0, 409.0));
                }
            }
            'K' | 'k' => {
                // Six digits are an RGB colour; a theme colour (`01+000`) stays the text's own.
                let code: String = chars[i..].iter().take(6).collect();
                sec.color = u32::from_str_radix(&code, 16).ok().filter(|_| code.len() == 6 && !code.starts_with('+')).map(|v| {
                    let [_, r, g, b] = v.to_be_bytes();
                    [r, g, b]
                });
                i = (i + 6).min(chars.len());
            }
            // Underline, strike, super/subscript, picture: not rendered.
            _ => {}
        }
    }
    out
}

pub(super) fn draw_header_footer(pg: &mut Page, lay: &SheetLayout, which: gridcraft_model::HfPage, cx: &HfContext) {
    let [_, _, _, _, hm, fm] = lay.margins;
    let (l, r) = lay.hf_sides();
    let text_scale = lay.hf_text_scale();
    let pw = lay.page_w;
    let ph = lay.page_h;
    for (spec, header) in [(lay.settings.hf(which, false), true), (lay.settings.hf(which, true), false)] {
        if spec.is_empty() {
            continue;
        }
        let secs = expand_header_footer(spec, cx);
        for (i, sec) in secs.iter().enumerate() {
            if sec.text.trim().is_empty() {
                continue;
            }
            let lines = sec.lines();
            let height: f32 = lines.iter().map(|(_, size)| size * text_scale * 1.2).sum();
            let last = lines.last().map_or(0.0, |(_, size)| size * text_scale);
            // The baselines: a header's first line hangs from its margin, a footer's last one stands on its.
            let mut top = if header { hm } else { ph - fm - last * 0.22 - last * 0.8 - (height - last * 1.2) };
            for (runs, size) in &lines {
                let line = size * text_scale;
                let styled = |run: &HfRun| (Font::styled(gridcraft_pdf::Family::Sans, run.bold, run.italic), run.points() * text_scale);
                let width: f32 = runs.iter().map(|run| gridcraft_pdf::text_width(styled(run).0, styled(run).1, &run.text)).sum();
                let mut x = match i {
                    0 => l,
                    1 => (pw - width) / 2.0,
                    _ => pw - r - width,
                };
                for run in runs {
                    let (font, size) = styled(run);
                    pg.text(x, top + line * 0.8, size, font, run.color.unwrap_or([0, 0, 0]), &run.text);
                    x += gridcraft_pdf::text_width(font, size, &run.text);
                }
                top += line * 1.2;
            }
        }
    }
}
