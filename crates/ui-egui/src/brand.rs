//! Gradespace Sheets' names, and the one place upstream's names become ours on screen.
//!
//! This program is a fork of GridCraft. Upstream's brand terms (`docs/brand/LICENSE-brand.txt`)
//! ask forks to take the ArtCraft and GridCraft names and logos off what people see, and allow the
//! plain statement of origin kept in [`ORIGIN`]. Upstream's logo files are gone from `docs/brand/`.
//!
//! Most interface text is a translation key: the English sentence upstream wrote, looked up in the
//! language catalogs (`i18n/*.rs`). Rewriting those sentences in the source would lose every
//! translation and conflict with each upstream release, so they stay as upstream wrote them and
//! are renamed as they are shown ([`shown`], called from `i18n`). Strings that never pass through
//! `i18n` are renamed in the source by `scripts/gs-rebrand.py`; when one of those is translated
//! after all, `i18n` looks it up under upstream's spelling ([`upstream_key`]).
//! `scripts/gs-brand-check.sh` checks both.

use std::collections::HashMap;
use std::sync::Mutex;

/// The product's name.
pub const PRODUCT: &str = "Gradespace Sheets";
/// The suite it belongs to.
pub const SUITE: &str = "Gradespace Suite";
/// The company that publishes it.
pub const COMPANY: &str = "Gradespace Ltd";
/// What the About box says about the product.
pub const BLURB: &str = "A spreadsheet that runs on your own computer and opens and saves Excel workbooks.";
/// Where this program comes from. Shown in the About box, and never renamed.
pub const ORIGIN: &str = "Gradespace Sheets is based on GridCraft by the ArtCraft team.";
/// Upstream's copyright line, kept as the licence requires, with ours after it.
pub const COPYRIGHT: &str =
    "MIT OR Apache-2.0. Copyright (c) 2026 ArtCraft Team and the GridCraft contributors. Gradespace changes copyright (c) 2026 Gradespace Ltd.";
/// The fork's source.
pub const SOURCE_URL: &str = "https://github.com/thegradespace/sheets";
/// Where problems with this fork are reported.
pub const ISSUES_URL: &str = "https://github.com/thegradespace/sheets/issues";
/// What changed in each version.
pub const RELEASES_URL: &str = "https://github.com/thegradespace/sheets/releases";
/// Where people write for help.
pub const SUPPORT_EMAIL: &str = "support@thegradespace.com";
/// Upstream's source.
pub const UPSTREAM_URL: &str = "https://github.com/storytold/gridcraft";
/// The app id: the macOS bundle, the Linux desktop entry and icon, the Windows window id.
pub const APP_ID: &str = "com.gradespace.sheets";

/// Gradespace blue, the interface accent (the app's own green, #17804A, is for its icon only).
pub const ACCENT: [u8; 3] = [0x24, 0x1A, 0xD0];

/// Whether the interface offers a community chat. Upstream's menu item opened upstream's Discord,
/// where nobody can help with this fork, so it is gone until Gradespace has a place of its own.
pub const COMMUNITY_CHAT: bool = false;

/// The Gradespace look for the shared library's own dialogs and controls (the update, print and
/// settings dialogs): every surface, line, text and accent colour in light and dark, and the
/// corner shapes. This app's own chrome takes the same colours from `theme::Tokens`. `None` only if
/// the file built into the app does not parse, which a test rules out; the library's own look
/// then stays.
pub fn theme() -> Option<std::sync::Arc<craft_theme::ThemeDef>> {
    static THEME: std::sync::LazyLock<Option<std::sync::Arc<craft_theme::ThemeDef>>> = std::sync::LazyLock::new(|| {
        craft_theme::format::parse(include_bytes!("gradespace-theme.json")).ok().map(|file| std::sync::Arc::new(file.theme))
    });
    THEME.clone()
}

/// Upstream's names and ours, longest first so "GridCraft Nightly" is not half-renamed.
const RENAMES: &[(&str, &str)] = &[
    ("GridCraft Nightly", "Gradespace Sheets Nightly"),
    ("ArtCraft Launcher", SUITE),
    // The possessive of a name ending in "s".
    ("GridCraft's", "Gradespace Sheets'"),
    ("GridCraft", PRODUCT),
    ("Gridcraft", PRODUCT),
    ("ArtCraft", "Gradespace"),
];

/// Text that states where the program comes from or who holds its copyright stays as written.
fn kept_as_written(text: &str) -> bool {
    text.contains("based on GridCraft by the ArtCraft team") || text.contains("Copyright (c)")
}

/// Whether `text` names upstream's product or team.
pub fn names_upstream(text: &str) -> bool {
    text.contains("GridCraft") || text.contains("Gridcraft") || text.contains("ArtCraft")
}

/// `text` with upstream's names replaced by ours.
pub fn renamed(text: &str) -> String {
    if !names_upstream(text) || kept_as_written(text) {
        return text.to_string();
    }
    RENAMES.iter().fold(text.to_string(), |text, (theirs, ours)| text.replace(theirs, ours))
}

/// The translation key upstream wrote for `text`, a string `scripts/gs-rebrand.py` renamed in the
/// source (`None` when it names none of ours). The catalogs know upstream's spelling only.
pub fn upstream_key(text: &str) -> Option<String> {
    if !text.contains("Gradespace") {
        return None;
    }
    let back = [
        ("Gradespace Sheets Nightly", "GridCraft Nightly"),
        (SUITE, "ArtCraft Launcher"),
        ("Gradespace Sheets' ", "GridCraft's "),
        (PRODUCT, "GridCraft"),
        ("Gradespace", "ArtCraft"),
    ];
    Some(back.iter().fold(text.to_string(), |text, (ours, theirs)| text.replace(ours, theirs)))
}

/// `text` as the interface shows it: upstream's names replaced by ours. Text that names neither
/// comes back as it is. A renamed string is kept for the life of the program, once per distinct
/// string (a few dozen, the interface strings that name the product), so callers can go on
/// holding a plain `&str`.
pub fn shown(text: &str) -> &str {
    if !names_upstream(text) || kept_as_written(text) {
        return text;
    }
    kept(text)
}

/// [`renamed`] `text`, kept for the life of the program (once per distinct string).
pub fn kept(text: &str) -> &'static str {
    static SHOWN: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut shown = SHOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let shown = shown.get_or_insert_with(HashMap::new);
    if let Some(ours) = shown.get(text) {
        return ours;
    }
    let ours: &'static str = Box::leak(renamed(text).into_boxed_str());
    shown.insert(text.to_string(), ours);
    ours
}

/// Whether English text is shown in British spelling. The app turns it on as it starts; tests read
/// the sentences as upstream wrote them.
static BRITISH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Shows the English interface in British spelling from here on.
pub fn use_british_spelling() {
    BRITISH.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// American spellings in the interface and ours. The start of a word is enough: "color" covers
/// "Colors" and "colorful".
const SPELLINGS: &[(&str, &str)] = &[
    ("recolor", "recolour"),
    ("color", "colour"),
    ("customiz", "customis"),
    ("personaliz", "personalis"),
    ("organiz", "organis"),
    ("capitaliz", "capitalis"),
    ("recogniz", "recognis"),
    ("minimiz", "minimis"),
    ("maximiz", "maximis"),
    ("synchroniz", "synchronis"),
    ("optimiz", "optimis"),
    ("summariz", "summaris"),
    ("favorite", "favourite"),
    ("behavior", "behaviour"),
    ("grayscale", "greyscale"),
    ("gray", "grey"),
    ("centimeter", "centimetre"),
    ("millimeter", "millimetre"),
    ("centered", "centred"),
    ("center", "centre"),
    ("canceled", "cancelled"),
    ("labeled", "labelled"),
];

/// One word in British spelling, its capitals kept; `None` when it is spelled the same.
fn respelled(word: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    let (theirs, ours) = SPELLINGS.iter().find(|(theirs, _)| lower.starts_with(theirs))?;
    let start = word.get(..theirs.len())?;
    let start = if start.chars().all(|c| c.is_ascii_uppercase()) {
        ours.to_ascii_uppercase()
    } else if start.starts_with(|c: char| c.is_ascii_uppercase()) {
        format!("{}{}", ours.get(..1)?.to_ascii_uppercase(), ours.get(1..)?)
    } else {
        (*ours).to_string()
    };
    Some(format!("{start}{}", word.get(theirs.len()..)?))
}

/// `text` in British spelling. A `{name}` stands for a value filled in later and stays as it is,
/// and so does anything that is not plain words (an address, a command's id).
pub fn british(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let end = if c == '{' {
            rest.find('}').map_or(rest.len(), |i| i + 1)
        } else if c.is_ascii_alphabetic() {
            rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len())
        } else {
            c.len_utf8()
        };
        let (word, after) = rest.split_at(end);
        // "text.color" and "color_name" name something; "Colors." ends a sentence.
        let joined = |c: Option<char>| matches!(c, Some('_' | '/' | '@' | '\\'));
        let dotted = after.strip_prefix('.').is_some_and(|a| a.starts_with(|c: char| c.is_ascii_alphanumeric()))
            || (out.ends_with('.') && !out.ends_with(". ") && out.len() > 1);
        let plain = c.is_ascii_alphabetic() && !joined(out.chars().last()) && !joined(after.chars().next()) && !dotted;
        match plain.then(|| respelled(word)).flatten() {
            Some(ours) => out.push_str(&ours),
            None => out.push_str(word),
        }
        rest = after;
    }
    out
}

/// English interface text as shown: our names, in British spelling once the app asks for it.
pub fn shown_in_english(text: &str) -> &str {
    let text = shown(text);
    if !BRITISH.load(std::sync::atomic::Ordering::Relaxed) || kept_as_written(text) {
        return text;
    }
    static SPELLED: Mutex<Option<HashMap<String, Option<&'static str>>>> = Mutex::new(None);
    let mut spelled = SPELLED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let spelled = spelled.get_or_insert_with(HashMap::new);
    if let Some(ours) = spelled.get(text) {
        return ours.unwrap_or(text);
    }
    let ours = british(text);
    let ours: Option<&'static str> = (ours != text).then(|| &*Box::leak(ours.into_boxed_str()));
    spelled.insert(text.to_string(), ours);
    ours.unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;

    #[test]
    fn american_spellings_become_british_and_names_of_things_stay() {
        assert_eq!(british("Text Highlight Color"), "Text Highlight Colour");
        assert_eq!(british("Customize the Ribbon\u{2026}"), "Customise the Ribbon\u{2026}");
        assert_eq!(british("Change\nColors"), "Change\nColours");
        assert_eq!(british("Recolor a one-color picture. Colors."), "Recolour a one-colour picture. Colours.");
        assert_eq!(british("Color: {color}"), "Colour: {color}");
        assert_eq!(british("Center, Centered, CENTER"), "Centre, Centred, CENTRE");
        assert_eq!(british("Grayscale and Light Gray"), "Greyscale and Light Grey");
        for same in ["Size", "Resize", "Prize", "format.color", "a/color/b", "color_name", "Text", "État"] {
            assert_eq!(british(same), same);
        }
        assert_eq!(shown_in_english("Font Color"), "Font Color", "only once the app asks for it");
    }

    #[test]
    fn the_gradespace_theme_file_is_valid() {
        assert!(theme().is_some());
    }

    #[test]
    fn upstream_names_become_ours() {
        assert_eq!(shown("About GridCraft"), "About Gradespace Sheets");
        assert_eq!(shown("GridCraft Nightly is updated by ArtCraft Launcher."), "Gradespace Sheets Nightly is updated by Gradespace Suite.");
        assert_eq!(shown("Join the ArtCraft Discord"), "Join the Gradespace Discord");
        assert_eq!(shown("Save"), "Save");
        assert_eq!(renamed("Quit GridCraft"), "Quit Gradespace Sheets");
        assert_eq!(renamed("over GridCraft's limit"), "over Gradespace Sheets' limit");
    }

    #[test]
    fn a_renamed_source_string_is_looked_up_under_upstreams_key() {
        assert_eq!(upstream_key("About\nGradespace Sheets").as_deref(), Some("About\nGridCraft"));
        assert_eq!(upstream_key("Save"), None);
        // The ribbon's button label was renamed in the source; its translation is still found.
        let ru = Language::Ru.tr("About\nGradespace Sheets");
        assert_ne!(ru, "About\nGradespace Sheets", "the Russian label is found under upstream's key");
        assert!(ru.contains(PRODUCT) && !names_upstream(ru), "{ru:?}");
    }

    #[test]
    fn a_renamed_string_is_kept_once() {
        let (a, b) = (shown("Quit GridCraft"), shown("Quit GridCraft"));
        assert!(std::ptr::eq(a, b));
    }

    #[test]
    fn origin_and_copyright_are_never_renamed() {
        assert_eq!(shown(ORIGIN), ORIGIN);
        assert_eq!(shown(COPYRIGHT), COPYRIGHT);
        assert!(ORIGIN.contains("based on GridCraft by the ArtCraft team"));
        assert!(COPYRIGHT.contains("ArtCraft Team and the GridCraft contributors"));
    }

    #[test]
    fn interface_text_names_us_in_every_language() {
        let keys = ["About GridCraft", "About\nGridCraft", "How agents drive GridCraft (MCP / control channel)"];
        for lang in Language::ALL {
            for key in keys {
                let text = lang.tr(key);
                assert!(!names_upstream(text), "{lang:?} shows {text:?} for {key:?}");
            }
        }
        assert_eq!(Language::En.tr("About GridCraft"), "About Gradespace Sheets");
        assert_eq!(crate::channel::name_for(crate::channel::Channel::Stable), PRODUCT);
    }

    #[test]
    fn no_command_label_names_upstream() {
        let session = gridcraft_engine::Session::new();
        let commands = session.commands();
        for info in &commands {
            for lang in Language::ALL {
                let label = lang.tr(info.label);
                assert!(!names_upstream(label), "{}: {label:?}", info.id);
            }
        }
        assert!(commands.len() > 300, "the registry was walked: {}", commands.len());
    }
}
