//! Names for Rust code from the names in a project.

use std::collections::BTreeSet;

const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "union", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Types of the prelude and of silka that generated code uses by name.
const TYPES: &[&str] = &[
    "App",
    "Appearance",
    "BadgeTone",
    "BadgeVariant",
    "Box",
    "BuildCtx",
    "ButtonVariant",
    "Clone",
    "Color",
    "ColorToken",
    "ControlToken",
    "Copy",
    "Data",
    "DatePickerState",
    "Debug",
    "Default",
    "Dismiss",
    "Err",
    "Error",
    "Fields",
    "FontToken",
    "IconName",
    "ImageFit",
    "Input",
    "Iterator",
    "Kind",
    "Memory",
    "MenuState",
    "None",
    "NumberFormat",
    "Ok",
    "Option",
    "OverlayBuilder",
    "Page",
    "Pages",
    "Parts",
    "PerRow",
    "Place",
    "Places",
    "Preset",
    "Question",
    "RadiusToken",
    "Rc",
    "Remembered",
    "Request",
    "Result",
    "Row",
    "Runtime",
    "Secrets",
    "Self",
    "Session",
    "Shelf",
    "Signal",
    "Some",
    "Source",
    "SpaceToken",
    "State",
    "String",
    "Table",
    "TableMemory",
    "TextAlign",
    "ToastTone",
    "Token",
    "Track",
    "Trend",
    "Ui",
    "Value",
    "Variables",
    "Vec",
    "View",
];

/// `Order e-mail` becomes `order_e_mail`.
pub fn snake(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut before = ' ';
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            let new_word = c.is_ascii_uppercase() && before.is_ascii_lowercase();
            if new_word && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
        before = c;
    }
    let out = out.trim_end_matches('_');
    if out.is_empty() {
        return fallback.to_string();
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        return format!("{fallback}_{out}");
    }
    if KEYWORDS.contains(&out) {
        return format!("{out}_");
    }
    out.to_string()
}

/// `order_item` becomes `OrderItem`.
pub fn pascal(snake: &str) -> String {
    let mut out = String::new();
    for part in snake.split('_').filter(|part| !part.is_empty()) {
        let (first, rest) = part.split_at(1);
        out.push_str(&first.to_ascii_uppercase());
        out.push_str(rest);
    }
    if TYPES.contains(&out.as_str()) {
        out.push_str("Item");
    }
    out
}

/// One of many: `companies` becomes `company`.
pub fn singular(snake: &str) -> String {
    let many = [
        ("ies", "y"),
        ("sses", "ss"),
        ("xes", "x"),
        ("ches", "ch"),
        ("shes", "sh"),
    ];
    for (end, one) in many {
        if let Some(start) = snake.strip_suffix(end).filter(|start| start.len() > 1) {
            return format!("{start}{one}");
        }
    }
    match snake.strip_suffix('s') {
        Some(one) if one.len() > 1 && !one.ends_with(['s', 'u', 'i']) => one.to_string(),
        _ => snake.to_string(),
    }
}

/// Names that are used in one place, so that every new one is different.
#[derive(Debug, Clone, Default)]
pub struct Taken(BTreeSet<String>);

impl Taken {
    pub fn with(names: &[&str]) -> Self {
        Self(names.iter().map(|name| name.to_string()).collect())
    }

    /// The name, or the name with a number when it is taken.
    pub fn free(&mut self, wanted: &str) -> String {
        let wanted = wanted.trim_end_matches('_');
        let plain = if KEYWORDS.contains(&wanted) {
            format!("{wanted}_")
        } else {
            wanted.to_string()
        };
        let name = std::iter::once(plain)
            .chain((2_u32..).map(|number| format!("{wanted}_{number}")))
            .find(|name| !self.0.contains(name))
            .unwrap_or_default();
        self.0.insert(name.clone());
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_identifiers() {
        for (name, wanted) in [
            ("customers", "customers"),
            ("signIn", "sign_in"),
            ("sign-in", "sign_in"),
            ("Total (USD)", "total_usd"),
            ("type", "type_"),
            ("2024 plan", "page_2024_plan"),
            ("Größe", "gr_e"),
            ("顧客", "page"),
            ("__", "page"),
        ] {
            assert_eq!(snake(name, "page"), wanted);
        }
        assert_eq!(pascal("order_item"), "OrderItem");
        assert_eq!(pascal("view"), "ViewItem");
        assert_eq!(singular("companies"), "company");
        assert_eq!(singular("status"), "status");
        assert_eq!(singular("orders"), "order");
        assert_eq!(singular("address"), "address");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let mut taken = Taken::with(&["app"]);
        assert_eq!(taken.free("app"), "app_2");
        assert_eq!(taken.free("app"), "app_3");
        assert_eq!(taken.free("type"), "type_");
        assert_eq!(taken.free("type_"), "type_2");
    }
}
