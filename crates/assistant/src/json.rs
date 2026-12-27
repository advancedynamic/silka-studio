//! JSON as models write it: usually right, sometimes with a comma too many, a
//! bracket forgotten or the end missing. What is clear is read; the rest of
//! the crate then decides whether it makes sense.

use serde_json::{Map, Value as Json};

/// Deeper than any sound answer.
const MAX_DEPTH: usize = 80;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Loose {
    pub json: Json,
    /// The text ended before the JSON did.
    pub cut: bool,
}

/// Reads an object or a list out of a text, with words or a code block around
/// it. `None` when there is none.
pub(crate) fn read(text: &str) -> Option<Loose> {
    let text = text.trim();
    if let Ok(json @ (Json::Object(_) | Json::Array(_))) = serde_json::from_str(text) {
        return Some(Loose { json, cut: false });
    }
    let start = text.find(['{', '['])?;
    let mut reader = Reader {
        text: &text[start..],
        at: 0,
        cut: false,
    };
    let json = reader.value(0)?;
    Some(Loose {
        json,
        cut: reader.cut,
    })
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    cut: bool,
}

impl Reader<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    /// Skips what stands between values: blanks, and any of `also`.
    fn skip(&mut self, also: &str) {
        while let Some(c) = self.peek() {
            if !(c.is_whitespace() || also.contains(c)) {
                break;
            }
            self.at += c.len_utf8();
        }
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip("");
        match self.peek() {
            None => {
                self.cut = true;
                None
            }
            Some('{') => self.object(depth),
            Some('[') => self.array(depth),
            Some('"') => self.string().map(Json::String),
            Some(_) => self.word(),
        }
    }

    fn object(&mut self, depth: usize) -> Option<Json> {
        self.next();
        let mut map = Map::new();
        loop {
            self.skip(",");
            match self.peek() {
                None => {
                    self.cut = true;
                    break;
                }
                Some('}') => {
                    self.next();
                    break;
                }
                // The brace was forgotten: the list around this one ends or goes
                // on with the next item.
                Some(']' | '{') => break,
                Some(_) => {}
            }
            let key = match self.peek() {
                Some('"') => self.string()?,
                _ => self.until(":,{}[]\n"),
            };
            self.skip("");
            if self.peek() != Some(':') {
                if self.peek().is_none() {
                    self.cut = true;
                    break;
                }
                return None;
            }
            self.next();
            let value = self.value(depth + 1);
            match value {
                // Half a value would change what is meant.
                Some(value) if !(self.cut && is_half(&value)) => {
                    map.insert(key.trim().to_string(), value);
                }
                Some(_) => {}
                None if self.cut => {}
                None => return None,
            }
            if self.cut {
                break;
            }
        }
        Some(Json::Object(map))
    }

    fn array(&mut self, depth: usize) -> Option<Json> {
        self.next();
        let mut list = Vec::new();
        loop {
            self.skip(",");
            match self.peek() {
                None => {
                    self.cut = true;
                    break;
                }
                Some(']') => {
                    self.next();
                    break;
                }
                Some('}') => break,
                Some(_) => {}
            }
            let value = self.value(depth + 1);
            if self.cut {
                // Only `{"steps": [..` needs its unfinished parts looked at,
                // to go on inside of them; an unfinished item is left out.
                if depth == 0 {
                    list.extend(value);
                }
                break;
            }
            list.push(value?);
        }
        Some(Json::Array(list))
    }

    fn string(&mut self) -> Option<String> {
        self.next();
        let mut text = String::new();
        loop {
            match self.next() {
                None => {
                    self.cut = true;
                    return Some(text);
                }
                Some('"') => return Some(text),
                Some('\\') => match self.next() {
                    None => {
                        self.cut = true;
                        return Some(text);
                    }
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some('r') => text.push('\r'),
                    Some('b' | 'f') => {}
                    Some('u') => text.push(self.unicode()),
                    Some(other) => text.push(other),
                },
                Some(c) => text.push(c),
            }
        }
    }

    fn unicode(&mut self) -> char {
        let mut one = || {
            let digits = self.text.get(self.at..self.at + 4)?;
            let code = u32::from_str_radix(digits, 16).ok()?;
            self.at += 4;
            Some(code)
        };
        let Some(first) = one() else {
            return '\u{FFFD}';
        };
        if (0xD800..0xDC00).contains(&first) && self.text[self.at..].starts_with("\\u") {
            let back = self.at;
            self.at += 2;
            let digits = self.text.get(self.at..self.at + 4);
            let second = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
            if let Some(second @ 0xDC00..=0xDFFF) = second {
                self.at += 4;
                let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                return char::from_u32(code).unwrap_or('\u{FFFD}');
            }
            self.at = back;
        }
        char::from_u32(first).unwrap_or('\u{FFFD}')
    }

    fn until(&mut self, ends: &str) -> String {
        let from = self.at;
        while let Some(c) = self.peek() {
            if ends.contains(c) {
                break;
            }
            self.at += c.len_utf8();
        }
        self.text[from..self.at].trim().to_string()
    }

    /// A number, `true`, `null`, or a text without quotes.
    fn word(&mut self) -> Option<Json> {
        let word = self.until(",]}\n");
        self.cut |= self.peek().is_none();
        match word.as_str() {
            "" => None,
            "true" | "True" => Some(Json::Bool(true)),
            "false" | "False" => Some(Json::Bool(false)),
            "null" | "None" | "undefined" => Some(Json::Null),
            other => Some(serde_json::from_str(other).unwrap_or_else(|_| Json::String(word))),
        }
    }
}

/// Whether a value that was cut off is a piece of text or a number, and not a
/// container that can be used as far as it goes.
fn is_half(value: &Json) -> bool {
    !matches!(value, Json::Object(_) | Json::Array(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn whole(text: &str) -> Json {
        let loose = read(text).unwrap_or_else(|| panic!("{text}"));
        assert!(!loose.cut, "{text}");
        loose.json
    }

    #[test]
    fn small_mistakes_are_forgiven() {
        assert_eq!(whole("{\"a\": 1}"), json!({"a": 1}));
        assert_eq!(
            whole("Here:\n```json\n{\"a\": [1, 2,],}\n```"),
            json!({"a": [1, 2]})
        );
        assert_eq!(
            whole("{a: true, \"b\": None}"),
            json!({"a": true, "b": null})
        );
        assert_eq!(whole("{\"a\": \"two\nlines\"}"), json!({"a": "two\nlines"}));
        assert_eq!(
            whole("{\"steps\": [{\"a\": {\"b\": 1}, {\"c\": 2}]}"),
            json!({"steps": [{"a": {"b": 1}}, {"c": 2}]}),
        );
        assert_eq!(whole("{\"a\": [{\"b\": 1}}"), json!({"a": [{"b": 1}]}));
        assert_eq!(
            whole(r#"[,"\u00e9 \ud83d\ude00 \"x\""]"#),
            json!(["é 😀 \"x\""])
        );
    }

    #[test]
    fn an_answer_that_was_cut_keeps_what_was_finished() {
        let loose = read(r#"{"steps": [{"a": 1}, {"b": 2}, {"c": "thr"#).unwrap();
        assert!(loose.cut);
        assert_eq!(loose.json, json!({"steps": [{"a": 1}, {"b": 2}]}));
    }

    #[test]
    fn nonsense_is_nothing() {
        for text in ["", "hello", "{\"a\" 1}"] {
            assert_eq!(read(text), None, "{text}");
        }
        assert_eq!(read(&"[".repeat(5000)), None);
    }
}
