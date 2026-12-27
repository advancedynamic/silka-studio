//! A curl command. Only its words are read; nothing of it is run.

use super::{build, error, plain, sent, ImportError, Imported, Request};
use crate::document::Value;
use crate::formula::field_path;
use crate::source::{BodyKind, Method};

pub(super) fn is_curl(text: &str) -> bool {
    let text = text.trim_start().trim_start_matches(['$', '%', '>']);
    let first = text.split_whitespace().next().unwrap_or_default();
    let name = first.rsplit(['/', '\\']).next().unwrap_or_default();
    ["curl", "curl.exe"].contains(&name)
}

pub(super) fn read(text: &str) -> Result<Imported, ImportError> {
    if !is_curl(text) {
        return Err(error(
            "This is not a curl command. It has to start with the word curl.",
        ));
    }
    let words = words(text)?;
    let start = words
        .iter()
        .position(|word| is_curl(word))
        .map_or(1, |at| at + 1);
    let mut result = Imported::default();
    let mut request = Request::new("", Method::Get, "");
    let mut method = None;
    let mut data: Vec<String> = Vec::new();
    let mut parts: Vec<(String, Value, bool)> = Vec::new();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut in_address = false;
    let mut is_json = false;
    let mut address = String::new();

    let mut rest = words[start.min(words.len())..].iter().cloned();
    while let Some(word) = rest.next() {
        // A second command behind the first one is somebody else's business.
        if ["|", "||", "&&", "&", ";", ">", "<"].contains(&word.as_str()) {
            break;
        }
        let (option, mut given) = option_of(&word);
        let Some(option) = option else {
            if address.is_empty() {
                address = word;
            }
            continue;
        };
        if TAKES_VALUE.contains(&option.as_str()) && given.is_none() {
            given = rest.next();
        }
        let value = given.unwrap_or_default();
        match option.as_str() {
            "-X" | "--request" => {
                method = Some(super::postman::method_of(&value).ok_or_else(|| {
                    error(format!("Requests with {value} are not possible here."))
                })?);
            }
            "--url" => address = value,
            "-H" | "--header" => {
                if let Some((name, value)) = value.split_once(':') {
                    headers.push((name.trim().into(), value.trim().into()));
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" => {
                if value.starts_with('@') && option != "--data-raw" {
                    result.note(
                        "The command sends a file as its body. That was left out; use a form \
                         with a file instead.",
                    );
                } else {
                    data.push(value);
                }
            }
            "--data-urlencode" => {
                let (name, value) = value.split_once('=').unwrap_or(("", value.as_str()));
                data.push(if name.is_empty() {
                    escaped(value)
                } else {
                    format!("{name}={}", escaped(value))
                });
            }
            "--json" => {
                is_json = true;
                data.push(value);
            }
            "-F" | "--form" | "--form-string" => {
                if let Some((name, value)) = value.split_once('=') {
                    let is_file = option != "--form-string" && value.starts_with(['@', '<']);
                    let value = if is_file {
                        Value::formula(field_path("input", name))
                    } else {
                        Value::text(plain(value))
                    };
                    parts.push((name.into(), value, is_file));
                }
            }
            "-u" | "--user" => headers.push(("Authorization".into(), "Basic key".into())),
            "--oauth2-bearer" => headers.push(("Authorization".into(), "Bearer key".into())),
            "-b" | "--cookie" => headers.push(("Cookie".into(), value)),
            "-G" | "--get" => in_address = true,
            "-I" | "--head" => {
                return Err(error(
                    "Requests with HEAD bring no data, so there is nothing to show.",
                ));
            }
            _ => {}
        }
    }

    if address.is_empty() {
        return Err(error("The command has no address."));
    }
    if !address.contains("://") {
        address = format!("http://{address}");
    }
    let (place, query) = address.split_once('?').unwrap_or((&address, ""));
    let mut query = query.split('#').next().unwrap_or_default().to_string();
    let place = place.split('#').next().unwrap_or_default();
    if place.contains('@') && super::path_of(place).find('@').is_none() {
        return Err(error(
            "The address has a user name in it. Take out everything between // and @.",
        ));
    }
    request.address = plain(place.trim_end_matches('/'));
    if in_address {
        for one in data.drain(..) {
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str(&one);
        }
    }
    for (name, value) in pairs(&query) {
        let value = Value::text(plain(&value));
        request.query_item(&name, value, &mut result);
    }
    let kind = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.to_lowercase())
        .unwrap_or_default();
    for (name, value) in &headers {
        request.header(name, value, &mut result);
        if let Some(crate::source::HeaderValue::Text(text)) =
            request.headers.last_mut().map(|header| &mut header.value)
        {
            if text == value {
                *text = plain(text);
            }
        }
    }

    let has_body = !data.is_empty() || !parts.is_empty();
    request.method = method.unwrap_or(if has_body { Method::Post } else { Method::Get });
    if !parts.is_empty() {
        request.body_kind = BodyKind::Multipart;
        request.files = parts
            .iter()
            .filter(|(_, _, is_file)| *is_file)
            .map(|(name, _, _)| name.clone())
            .collect();
        let fields = parts.into_iter().map(|(name, value, _)| (name, value));
        sent(&mut request, Value::Record(fields.collect()));
    } else if has_body {
        let text = data.join(if is_json { "" } else { "&" });
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(json) if is_json || !kind.contains("form") => {
                sent(&mut request, safe(Value::from_json(json)));
            }
            _ if kind.contains("json") || is_json => {
                return Err(error("The body of the command is not complete JSON."));
            }
            _ => {
                request.body_kind = BodyKind::Form;
                let fields = pairs(&text)
                    .into_iter()
                    .map(|(name, value)| (name, Value::text(plain(&value))));
                sent(&mut request, Value::Record(fields.collect()));
            }
        }
    }
    let title = if super::path_of(&request.address).is_empty() {
        "service"
    } else {
        "records"
    };
    build(title, vec![request], &mut result)?;
    Ok(result)
}

/// Texts of the command as texts, also when they have braces.
fn safe(value: Value) -> Value {
    match value {
        Value::Text(text) => Value::Text(plain(&text)),
        Value::List(items) => Value::List(items.into_iter().map(safe).collect()),
        Value::Record(fields) => {
            Value::Record(fields.into_iter().map(|(k, v)| (k, safe(v))).collect())
        }
        value => value,
    }
}

const TAKES_VALUE: &[&str] = &[
    "-X",
    "--request",
    "--url",
    "-H",
    "--header",
    "-d",
    "--data",
    "--data-raw",
    "--data-binary",
    "--data-ascii",
    "--data-urlencode",
    "--json",
    "-F",
    "--form",
    "--form-string",
    "-u",
    "--user",
    "--oauth2-bearer",
    "-b",
    "--cookie",
    "-A",
    "--user-agent",
    "-e",
    "--referer",
    "-o",
    "--output",
    "-c",
    "--cookie-jar",
    "-m",
    "--max-time",
    "--connect-timeout",
    "-x",
    "--proxy",
    "--cacert",
    "-E",
    "--cert",
    "--key",
    "-w",
    "--write-out",
    "--retry",
    "-T",
    "--upload-file",
    "--resolve",
    "-r",
    "--range",
    "--max-redirs",
    "-D",
    "--dump-header",
    "-K",
    "--config",
];

/// `-XPOST`, `-H=…`, `--url=…` and `-sSL` in their simple form.
fn option_of(word: &str) -> (Option<String>, Option<String>) {
    if let Some(long) = word.strip_prefix("--") {
        return match long.split_once('=') {
            Some((name, value)) => (Some(format!("--{name}")), Some(value.into())),
            None => (Some(word.into()), None),
        };
    }
    let Some(short) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) else {
        return (None, None);
    };
    for (at, letter) in short.char_indices() {
        let option = format!("-{letter}");
        if TAKES_VALUE.contains(&option.as_str()) {
            let value = &short[at + letter.len_utf8()..];
            return (Some(option), (!value.is_empty()).then(|| value.into()));
        }
        if letter == 'G' || letter == 'I' {
            return (Some(option), None);
        }
    }
    (Some(word.into()), None)
}

fn pairs(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (unescaped(name), unescaped(value))
        })
        .collect()
}

fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hex = |at: usize| (*bytes.get(at)? as char).to_digit(16);
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
            (b'+', ..) => out.push(b' '),
            (byte, ..) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn escaped(text: &str) -> String {
    text.replace('%', "%25")
        .replace('&', "%26")
        .replace('+', "%2B")
}

/// The words of a command line of a Mac, of Linux, or of Windows.
fn words(text: &str) -> Result<Vec<String>, ImportError> {
    // Windows continues a line with ^ and writes quotes as \" or ^".
    let is_windows = text.contains("^\n") || text.contains("^\r") || text.contains("^\"");
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars().peekable();
    let unfinished = || error("The command is not complete: a closing quote is missing.");
    while let Some(c) = chars.next() {
        match c {
            '\\' if !is_windows => match chars.next() {
                Some('\r') => {
                    chars.next_if_eq(&'\n');
                }
                Some('\n') | None => {}
                Some(next) => word.get_or_insert_default().push(next),
            },
            '^' if is_windows => match chars.next() {
                Some('\r') => {
                    chars.next_if_eq(&'\n');
                }
                Some('\n') | None => {}
                Some('"') => {
                    let word = word.get_or_insert_default();
                    windows_text(&mut chars, word, true).ok_or_else(unfinished)?;
                }
                Some(next) => word.get_or_insert_default().push(next),
            },
            '\'' if !is_windows => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next().ok_or_else(unfinished)? {
                        '\'' => break,
                        next => word.push(next),
                    }
                }
            }
            '$' if chars.peek() == Some(&'\'') => {
                chars.next();
                let word = word.get_or_insert_default();
                loop {
                    match chars.next().ok_or_else(unfinished)? {
                        '\'' => break,
                        '\\' => match chars.next().ok_or_else(unfinished)? {
                            'n' => word.push('\n'),
                            't' => word.push('\t'),
                            'r' => word.push('\r'),
                            'u' => {
                                let code: String = chars.by_ref().take(4).collect();
                                let code = u32::from_str_radix(&code, 16).ok();
                                word.extend(code.and_then(char::from_u32));
                            }
                            next => word.push(next),
                        },
                        next => word.push(next),
                    }
                }
            }
            '"' if is_windows => {
                let word = word.get_or_insert_default();
                windows_text(&mut chars, word, false).ok_or_else(unfinished)?;
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next().ok_or_else(unfinished)? {
                        '"' => break,
                        '\\' => match chars.next().ok_or_else(unfinished)? {
                            '\n' => {}
                            next @ ('"' | '\\' | '$' | '`') => word.push(next),
                            next => {
                                word.push('\\');
                                word.push(next);
                            }
                        },
                        next => word.push(next),
                    }
                }
            }
            c if c.is_whitespace() => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// Reads until the closing quote. `caret` when the quotes themselves are
/// written as `^"`, the way browsers copy a command.
fn windows_text(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    word: &mut String,
    caret: bool,
) -> Option<()> {
    loop {
        match chars.next()? {
            '^' if caret => match chars.next()? {
                '"' => return Some(()),
                '\\' if chars.peek() == Some(&'^') => {
                    // `^\^"` is a quote inside of the text.
                    chars.next();
                    word.push(chars.next()?);
                }
                next => word.push(next),
            },
            '\\' if chars.peek() == Some(&'"') => {
                chars.next();
                word.push('"');
            }
            '"' if !caret => return Some(()),
            next => word.push(next),
        }
    }
}
