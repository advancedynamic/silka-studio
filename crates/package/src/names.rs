//! Names of files and packages, made from the name and id of a project.

use studio_model::paths::path_defect;

/// The name of an application as a file name that every system accepts. The
/// letters of any language stay.
pub fn file_name(name: &str) -> String {
    let mut out = String::new();
    for c in one_line(name).chars() {
        // `/` and the like separate words in a name, so they become a dash.
        let c = if matches!(c, '/' | '\\' | ':' | '|' | '<' | '>' | '"' | '?' | '*') {
            '-'
        } else {
            c
        };
        // File names are limited to 255 bytes; this leaves room for the rest.
        if out.len() + c.len_utf8() > 120 {
            break;
        }
        out.push(c);
    }
    let out = out.trim_matches(|c: char| c == '.' || c == '-' || c.is_whitespace());
    if out.is_empty() {
        return "Application".into();
    }
    if path_defect(out).is_some() {
        // What is left are the names Windows keeps for devices, such as “Con”.
        return format!("Application {out}");
    }
    out.to_string()
}

/// A name for people, without line breaks and characters nobody can see. The
/// characters that turn the writing direction could make `exe.txt` out of
/// `txt.exe`.
pub fn one_line(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(*c,
                    '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}')
        })
        .collect();
    text.split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Small letters, digits and dashes, for names that people type or that go
/// through old programs. Without a usable letter it is the end of the id.
pub fn plain_name(name: &str, id: &str) -> String {
    let plain = |text: &str| {
        let mut out = String::new();
        for c in text.chars() {
            if c.is_ascii_alphanumeric() {
                out.push(c.to_ascii_lowercase());
            } else if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            if out.len() >= 60 {
                break;
            }
        }
        out.trim_matches('-').to_string()
    };
    let name = plain(name);
    if name.len() >= 2 {
        return name;
    }
    let end = plain(id.rsplit('.').next().unwrap_or(""));
    if end.len() >= 2 {
        end
    } else {
        "application".into()
    }
}

/// The name of the package on Linux, which is also the name of its files.
///
/// It is the whole id, not the name of the application: an application called
/// Git must not replace the `git` of the system.
pub fn linux_id(id: &str) -> String {
    id.to_ascii_lowercase()
}

/// Text inside XML, between tags and in attributes.
pub fn xml(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe_and_readable() {
        for (name, expected) in [
            ("My Shop", "My Shop"),
            ("Kopi é & Teh", "Kopi é & Teh"),
            ("客户", "客户"),
            ("In/Out: 2024?", "In-Out- 2024"),
            ("  a\tb\nc  ", "a b c"),
            ("..", "Application"),
            (".hidden", "hidden"),
            ("", "Application"),
            ("???", "Application"),
            ("Con", "Application Con"),
            ("nul.txt", "Application nul.txt"),
            ("photo\u{202E}gpj.exe", "photogpj.exe"),
        ] {
            assert_eq!(file_name(name), expected, "{name:?}");
        }
        let long = file_name(&"é".repeat(500));
        assert!(long.len() <= 120 && long.starts_with('é'));
        for name in ["a:b", "x*", "COM1", "a.", "\u{0}", "-"] {
            assert_eq!(path_defect(&file_name(name)), None, "{name:?}");
        }
    }

    #[test]
    fn plain_names() {
        assert_eq!(plain_name("My Shop!", "com.a.b"), "my-shop");
        assert_eq!(plain_name("客户", "com.mycompany.Customers"), "customers");
        assert_eq!(plain_name("客户", "com.x"), "application");
        assert_eq!(linux_id("com.MyCompany.Shop-2"), "com.mycompany.shop-2");
    }

    #[test]
    fn xml_text() {
        assert_eq!(xml(r#"<a & "b">'"#), "&lt;a &amp; &quot;b&quot;&gt;&apos;");
    }
}
