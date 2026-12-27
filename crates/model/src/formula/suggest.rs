//! What to offer while a formula is being typed.

use std::ops::Range;

use super::parser::{in_name, pieces, starts_name, Piece};
use super::Function;
use crate::names::NameInfo;

/// Something that can be typed at the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Shown in the list: a name, or a function with its values.
    pub title: String,
    /// A short explanation.
    pub detail: String,
    /// The text to put in place of `replace`.
    pub insert: String,
    /// What to replace, as byte offsets.
    pub replace: Range<usize>,
    /// Where the cursor goes, in bytes from the start of the inserted text.
    /// Between the parentheses for a function.
    pub cursor: usize,
}

/// Suggestions for a formula, best first. `cursor` is a byte offset; a cursor
/// inside a character or past the end is moved back to a valid place. Get
/// `names` from [`crate::names::names_at`].
pub fn suggest(source: &str, cursor: usize, names: &[NameInfo]) -> Vec<Suggestion> {
    let mut cursor = cursor.min(source.len());
    while !source.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let before = &source[..cursor];
    if in_quotes(before) {
        return Vec::new();
    }
    let start = before.len()
        - before
            .chars()
            .rev()
            .take_while(|c| in_name(*c))
            .map(char::len_utf8)
            .sum::<usize>();
    let typed = before[start..].to_lowercase();
    if typed.chars().next().is_some_and(|c| !starts_name(c)) {
        return Vec::new();
    }
    // The rest of a word the cursor stands in is replaced as well.
    let end = cursor
        + source[cursor..]
            .chars()
            .take_while(|c| in_name(*c))
            .map(char::len_utf8)
            .sum::<usize>();

    let (fields, with_functions) = match path_before(&before[..start]) {
        Path::None => (names, true),
        Path::Unclear => return Vec::new(),
        Path::Of(path) => match follow(names, &path) {
            Some(fields) => (fields, false),
            None => return Vec::new(),
        },
    };

    let mut found: Vec<(u8, Suggestion)> = Vec::new();
    for info in fields {
        if let Some(rank) = rank(&info.name, &info.title, &typed) {
            let insert = info.name.clone();
            // A field with spaces cannot follow a dot; its quoted form would
            // have to replace the dot as well, so leave those to the user.
            if !insert.chars().all(in_name) {
                continue;
            }
            found.push((
                rank,
                Suggestion {
                    title: info.name.clone(),
                    detail: info.detail(),
                    cursor: insert.len(),
                    insert,
                    replace: start..end,
                },
            ));
        }
    }
    if with_functions {
        let has_open = source[end..].trim_start().starts_with('(');
        for function in Function::ALL {
            // Without anything typed, the names alone are the better list.
            if typed.is_empty() {
                break;
            }
            if let Some(rank) = rank(function.name(), "", &typed) {
                let name = function.name();
                let insert = if has_open {
                    name.to_string()
                } else {
                    format!("{name}()")
                };
                let no_values = function.argument_count().1 == 0;
                let cursor = match (has_open, no_values) {
                    (true, _) => name.len(),
                    (false, true) => insert.len(),
                    (false, false) => insert.len() - 1,
                };
                found.push((
                    rank * 2 + 1,
                    Suggestion {
                        title: function.signature().to_string(),
                        detail: function.help().to_string(),
                        insert,
                        replace: start..end,
                        cursor,
                    },
                ));
            }
        }
    }
    // A name that is already complete needs no list.
    if let [(_, only)] = found.as_slice() {
        if only.insert == source[start..end] {
            return Vec::new();
        }
    }
    found.sort_by_key(|(rank, _)| *rank);
    found
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}

/// Suggestions inside a text with formulas in braces. Outside the braces there
/// are none.
pub fn suggest_in_text(template: &str, cursor: usize, names: &[NameInfo]) -> Vec<Suggestion> {
    let cursor = cursor.min(template.len());
    let shift = |start: usize, list: Vec<Suggestion>| {
        list.into_iter()
            .map(|mut item| {
                item.replace = item.replace.start + start..item.replace.end + start;
                item
            })
            .collect()
    };
    if let Ok(pieces) = pieces(template) {
        for piece in pieces {
            if let Piece::Formula { start, end } = piece {
                if (start..=end).contains(&cursor) {
                    return shift(start, suggest(&template[start..end], cursor - start, names));
                }
            }
        }
        return Vec::new();
    }
    // The closing brace is not typed yet: the last opening one counts.
    let mut open = None;
    let mut chars = template.char_indices().peekable();
    while let Some((at, c)) = chars.next().filter(|(at, _)| *at < cursor) {
        match c {
            '{' if chars.next_if(|(_, next)| *next == '{').is_some() => {}
            '{' => open = Some(at + 1),
            '}' => open = None,
            _ => {}
        }
    }
    match open {
        Some(start) => shift(start, suggest(&template[start..], cursor - start, names)),
        None => Vec::new(),
    }
}

/// How well a name fits what is typed; smaller is better.
fn rank(name: &str, title: &str, typed: &str) -> Option<u8> {
    let name = name.to_lowercase();
    if name.starts_with(typed) {
        Some(0)
    } else if name.contains(typed) || title.to_lowercase().contains(typed) {
        Some(1)
    } else {
        None
    }
}

fn in_quotes(before: &str) -> bool {
    let mut quote = None;
    for c in before.chars() {
        match quote {
            None if c == '"' || c == '\'' => quote = Some(c),
            Some(open) if c == open => quote = None,
            _ => {}
        }
    }
    quote.is_some()
}

enum Path {
    None,
    Of(Vec<String>),
    /// After something that is not a simple path, such as `FIRST(x).`.
    Unclear,
}

/// The names before the dot at the end of a text.
fn path_before(text: &str) -> Path {
    let mut rest = text;
    let mut path = Vec::new();
    while let Some(before) = rest.trim_end().strip_suffix('.') {
        let before = before.trim_end();
        let start = before.len()
            - before
                .chars()
                .rev()
                .take_while(|c| in_name(*c))
                .map(char::len_utf8)
                .sum::<usize>();
        if start == before.len() || !before[start..].starts_with(starts_name) {
            return Path::Unclear;
        }
        path.insert(0, before[start..].to_lowercase());
        rest = &before[..start];
    }
    if path.is_empty() {
        Path::None
    } else {
        Path::Of(path)
    }
}

fn follow<'a>(names: &'a [NameInfo], path: &[String]) -> Option<&'a [NameInfo]> {
    let mut fields = names;
    for name in path {
        fields = &fields
            .iter()
            .find(|info| info.name.to_lowercase() == *name)?
            .fields;
    }
    Some(fields)
}
