//! Characters neither the standard fonts nor the CJK font can show, drawn from the outlines of
//! bundled faces: Greek, Cyrillic and the like from Liberation Sans, and emoji from the same
//! one-colour faces the grid falls back to on screen.
use std::sync::OnceLock;

use skrifa::{FontRef, MetadataProvider, instance::Size};

use crate::{Font, arabic};

include!(concat!(env!("OUT_DIR"), "/latin_fonts.rs"));

/// A face outlines are taken from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    Arabic,
    Sans,
    SansBold,
    Emoji,
    Icons,
}

impl Source {
    fn bytes(self) -> Option<&'static [u8]> {
        let latin = |bold: bool| LATIN_FONTS.iter().find(|(style, _)| (*style == "Bold") == bold).map(|(_, bytes)| *bytes);
        match self {
            Source::Arabic => None,
            Source::Sans => latin(false),
            Source::SansBold => latin(true),
            Source::Emoji => Some(epaint_default_fonts::NOTO_EMOJI_REGULAR),
            Source::Icons => Some(epaint_default_fonts::EMOJI_ICON),
        }
    }

    pub(crate) fn font(self) -> Option<FontRef<'static>> {
        FontRef::from_index(self.bytes()?, 0).ok()
    }

    /// The size its glyphs are drawn at, in 1/1000 of the text's: emoji fill their em square, so
    /// they are drawn smaller to sit in the line, as on screen.
    pub(crate) fn size(self) -> f32 {
        match self {
            Source::Emoji => 810.0,
            Source::Icons => 900.0,
            _ => 1000.0,
        }
    }
}

/// Follows an emoji to pick its colour form, or joins two into one: takes no room.
pub(crate) fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200d}' | '\u{fe00}'..='\u{fe0f}')
}

/// Scripts the CJK font sets at their own width, so they stay with it.
fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11ff | 0x2e80..=0xa4cf | 0xac00..=0xd7ff | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xffef | 0x20000..=0x3ffff)
}

/// The face and glyph `c` is drawn from, with its advance in 1/1000 em. The caller has found that
/// the text faces can't encode it.
pub(crate) fn glyph(font: Font, c: char) -> Option<(Source, u32, f32)> {
    if is_wide(c) {
        return None;
    }
    let sans = if arabic::bold(font) { Source::SansBold } else { Source::Sans };
    [sans, Source::Emoji, Source::Icons].into_iter().find_map(|source| {
        let raw = source.font()?;
        let id = raw.charmap().map(c)?;
        let advance = raw.glyph_metrics(Size::new(source.size()), skrifa::instance::LocationRef::default()).advance_width(id)?;
        Some((source, id.to_u32(), advance))
    })
}

/// Whether `c` is drawn from outlines, whichever weight is asked for.
pub(crate) fn has(c: char) -> bool {
    is_joiner(c) || width(Font::Helvetica, c).is_some()
}

/// The advance of `c` in 1/1000 em. Text is measured one character at a time, so the answers for
/// the first plane and the emoji blocks are kept.
pub(crate) fn width(font: Font, c: char) -> Option<u16> {
    const KEPT: usize = 0x2_0000;
    static TABLES: [OnceLock<Vec<OnceLock<u16>>>; 2] = [OnceLock::new(), OnceLock::new()];
    if is_joiner(c) {
        return Some(0);
    }
    let look_up = || glyph(font, c).map_or(u16::MAX, |(_, _, w)| w.round().clamp(0.0, 10_000.0) as u16);
    let table = if arabic::bold(font) { TABLES.get(1) } else { TABLES.first() };
    let slot = table.and_then(|t| t.get_or_init(|| (0..KEPT).map(|_| OnceLock::new()).collect()).get(c as usize));
    let found = slot.map_or_else(look_up, |s| *s.get_or_init(look_up));
    (found != u16::MAX).then_some(found)
}
