//! Exact-match lookups over a line of cells that many formulas search: the positions of its
//! values, kept so that each search is one step instead of a walk of the whole line.

use gridcraft_core::Value;
use std::collections::HashMap;

/// The first and last position of every number, text and logical in a line of cells. It finds
/// exactly what an exact MATCH, VLOOKUP or XLOOKUP walking the line finds (`lookup_equal`):
/// numbers compare exactly, text without regard to case, and a value only equals its own type.
#[derive(Debug, Default)]
pub struct ExactIndex {
    numbers: HashMap<u64, (u32, u32)>,
    texts: HashMap<Box<str>, (u32, u32)>,
    bools: [Option<(u32, u32)>; 2],
}

impl ExactIndex {
    /// Adds the value at `pos`. Values must come in order of position. Blanks and errors are
    /// never found by a search, so they are left out.
    pub fn push(&mut self, pos: u32, v: &Value) {
        match v {
            Value::Number(n) if !n.is_nan() => self.numbers.entry(number_key(*n)).or_insert((pos, pos)).1 = pos,
            Value::Text(t) => {
                let key = text_key(t);
                match self.texts.get_mut(key.as_ref()) {
                    Some(found) => found.1 = pos,
                    None => {
                        self.texts.insert(key.into(), (pos, pos));
                    }
                }
            }
            Value::Bool(b) => {
                if let Some(slot) = self.bools.get_mut(usize::from(*b)) {
                    slot.get_or_insert((pos, pos)).1 = pos;
                }
            }
            _ => {}
        }
    }

    /// The first position holding `x`, or the last when `last`.
    pub fn find(&self, x: &Value, last: bool) -> Option<u32> {
        let found = match x {
            Value::Number(n) if !n.is_nan() => self.numbers.get(&number_key(*n)).copied(),
            Value::Text(t) => self.texts.get(text_key(t).as_ref()).copied(),
            Value::Bool(b) => self.bools.get(usize::from(*b)).copied().flatten(),
            _ => None,
        }?;
        Some(if last { found.1 } else { found.0 })
    }
}

/// Whether MATCH and VLOOKUP read `x` as a pattern (`*`, `?` or `~`) rather than plain text.
pub fn is_pattern(x: &Value) -> bool {
    matches!(x, Value::Text(t) if crate::criteria::has_wildcards(t))
}

/// Equal numbers have one key: `-0` is `0`.
fn number_key(n: f64) -> u64 {
    if n == 0.0 { 0 } else { n.to_bits() }
}

/// Texts that compare equal have one key: their lowercase letters, one by one (`str::to_lowercase`
/// treats a final sigma differently, `compare_text` doesn't).
fn text_key(t: &str) -> std::borrow::Cow<'_, str> {
    if t.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
        t.into()
    } else {
        t.chars().flat_map(char::to_lowercase).collect::<String>().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridcraft_core::CellError;

    /// Every value looked for in every line: the index answers what the walk answers.
    #[test]
    fn finds_what_a_walk_finds() {
        let line: Vec<Value> = vec![
            Value::Empty,
            Value::Number(0.3),
            Value::Number(0.1 + 0.2),
            Value::Number(-0.0),
            Value::from("Apple"),
            Value::from("apple"),
            Value::from("0"),
            Value::from(""),
            Value::Bool(true),
            Value::Error(CellError::NA),
            Value::from("ΟΔΟΣ"),
            Value::from("οδος"),
            Value::from("οδοσ"),
            Value::from("STRASSE"),
            Value::from("straße"),
            Value::from("İstanbul"),
            Value::from("كِتاب"),
            Value::from("كتاب"),
            Value::from("١٢"),
            Value::from("12"),
            Value::Number(12.0),
            Value::Number(0.0),
            Value::Bool(true),
            Value::Number(f64::NAN),
            Value::from("APPLE"),
        ];
        let mut index = ExactIndex::default();
        for (i, v) in line.iter().enumerate() {
            index.push(i as u32, v);
        }
        let missing = [Value::from("pear"), Value::Bool(false), Value::Number(7.0)];
        for x in line.iter().chain(&missing).filter(|x| !matches!(x, Value::Empty | Value::Error(_))) {
            let same = |v: &Value| crate::criteria::lookup_equal(x, v, false);
            assert_eq!(index.find(x, false).map(|p| p as usize), line.iter().position(same), "first {x:?}");
            assert_eq!(index.find(x, true).map(|p| p as usize), line.iter().rposition(same), "last {x:?}");
        }
    }
}
