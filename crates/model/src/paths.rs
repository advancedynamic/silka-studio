//! Names of files that are safe on every system.

/// The most characters in a path inside a project.
const MAX_PATH: usize = 240;

/// Why a relative path cannot be used, if it cannot.
///
/// A usable path has `/` between its parts, stays inside its folder, and means
/// the same file on macOS, Windows and Linux.
pub fn path_defect(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return Some("the path is empty");
    }
    if path.len() > MAX_PATH {
        return Some("the path is too long");
    }
    if path.starts_with('/') {
        return Some("the path must be inside the project");
    }
    path.split('/').find_map(part_defect)
}

fn part_defect(part: &str) -> Option<&'static str> {
    if part == ".." || part == "." {
        return Some("the path must be inside the project");
    }
    if part.is_empty() {
        return Some("a folder or file name is empty");
    }
    if part
        .chars()
        .any(|c| c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Some("the name has a character that some systems do not allow");
    }
    if part.ends_with('.') || part.ends_with(' ') {
        return Some("a name cannot end with a dot or a space");
    }
    if is_reserved(part) {
        return Some("the name is reserved by Windows");
    }
    None
}

/// Windows treats `con`, `con.txt` and the like as devices.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    ["COM", "LPT"].iter().any(|device| {
        stem.strip_prefix(device).is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!(chars.next(), Some('0'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
        })
    })
}

/// Whether the text can be the id of a page, which is also its file name. Only
/// small letters are allowed because macOS and Windows ignore the case.
pub fn is_page_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && !is_reserved(id)
}

/// A page id made from the name of the page: `Our Customers` → `our-customers`.
/// The result is always usable, but may already be taken.
pub fn page_id_from(name: &str) -> String {
    let mut id = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
        if id.len() >= 40 {
            break;
        }
    }
    let id = id.trim_end_matches('-').to_string();
    if is_page_id(&id) {
        id
    } else {
        "page".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_system_names_are_refused() {
        for bad in [
            "",
            "/etc/passwd",
            "../a",
            "assets/../../a",
            "assets/..",
            "./a",
            "a//b",
            "a/",
            "C:/a",
            "C:a",
            "a\\..\\b",
            "\\\\server\\x",
            "assets/con",
            "assets/NUL.png",
            "com1",
            "lpt².txt",
            "a.",
            "a ",
            "a\0b",
            "a\nb",
            "file:stream",
        ] {
            assert!(path_defect(bad).is_some(), "{bad:?} was accepted");
        }
        assert!(path_defect(&"a".repeat(300)).is_some());
        for good in [
            "assets/icon.png",
            "a",
            "assets/Foto kucing é.png",
            "com.txt",
            "..a",
            "console",
            "com10",
        ] {
            assert_eq!(path_defect(good), None, "{good:?}");
        }
    }

    #[test]
    fn page_ids() {
        assert_eq!(page_id_from("Our Customers!"), "our-customers");
        assert_eq!(page_id_from("  "), "page");
        assert_eq!(page_id_from("Con"), "page");
        assert_eq!(page_id_from("客户"), "page");
        for bad in ["", "Home", "a.b", "a/b", "-a", "nul", &"a".repeat(65)] {
            assert!(!is_page_id(bad), "{bad}");
        }
    }
}
