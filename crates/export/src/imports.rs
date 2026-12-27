//! The `use` lines of a generated file, from the names it uses.

use std::collections::{BTreeMap, BTreeSet};

/// Everything a generated file can use, by where it comes from. Names of the
/// prelude of silka are under `silka::prelude`.
const KNOWN: &[(&str, &[&str])] = &[
    ("std::sync", &["Arc"]),
    (
        "silka::prelude",
        &[
            "Appearance",
            "BadgeTone",
            "BuildCtx",
            "ButtonVariant",
            "ColorToken",
            "FontToken",
            "IconName",
            "MenuState",
            "Preset",
            "RadiusToken",
            "Runtime",
            "Signal",
            "SpaceToken",
            "ToastTone",
            "Trend",
            "View",
            "active_theme",
            "alert",
            "app",
            "area_chart",
            "badge",
            "banner",
            "bar_chart",
            "breadcrumb",
            "button",
            "card",
            "card_header",
            "checkbox",
            "column",
            "combo_box",
            "CrossAlign",
            "stack",
            "component",
            "crumb",
            "date_picker",
            "dialog",
            "div",
            "divider",
            "donut_chart",
            "file_field",
            "gauge_chart",
            "icon",
            "icon_button",
            "image",
            "line_chart",
            "menu",
            "navigation",
            "overlay_layer",
            "pagination",
            "pie_chart",
            "progress_bar",
            "progress_circle",
            "radio_group",
            "scaffold",
            "scroll_view",
            "select",
            "slider",
            "spacer",
            "split_view",
            "stat",
            "switch",
            "tab",
            "table",
            "tabs",
            "text",
            "text_area",
            "text_field",
            "expanded",
            "number_field",
        ],
    ),
    ("silka::chart", &["NumberFormat"]),
    ("silka::paint", &["Color", "Insets"]),
    ("silka::text", &["FontWeight", "TextAlign"]),
    ("silka::theme", &["ControlToken", "Token"]),
    (
        "silka::widgets",
        &["BadgeVariant", "ImageFit", "SelectState", "TabsVariant"],
    ),
    ("silka::widgets::combo_box", &["ComboBox"]),
    (
        "silka::widgets::date_picker",
        &["DatePicker", "DatePickerState"],
    ),
    ("silka::widgets::menu", &["Menu", "menu_item"]),
    ("silka::widgets::overlay", &["Dismiss", "OverlayBuilder"]),
    ("silka::widgets::select", &["Select"]),
    ("crate::app", &["CURRENCY"]),
    ("crate::data", &["Data"]),
    ("crate::pages", &["Page", "Pages"]),
    ("crate::state", &["App", "Variables"]),
    (
        "crate::kit::controls",
        &[
            "aligned",
            "at_most",
            "autocomplete",
            "date_field",
            "dropdown",
            "file_name",
            "fill",
            "high",
            "labelled",
            "nothing_here",
            "number_input",
            "read_date",
            "shown",
            "stretch",
            "texts",
            "up_to",
            "when_some",
            "wide",
            "with_name",
            "with_number",
        ],
    ),
    ("crate::kit::data_list", &["data_list"]),
    (
        "crate::kit::data_table",
        &["TableMemory", "data_column", "data_table", "every_column"],
    ),
    ("crate::kit", &["files", "formula"]),
    ("crate::kit::formula", &["Error", "Result", "Value"]),
    (
        "crate::kit::inputs",
        &[
            "Input",
            "PerRow",
            "check_all",
            "is_email",
            "is_web_address",
            "shortened",
        ],
    ),
    ("crate::kit::kept", &["Remembered", "Shelf"]),
    ("crate::kit::memory", &["Memory"]),
    ("crate::kit::names", &["color_named", "icon_named"]),
    ("crate::kit::oauth", &["OAuth"]),
    ("crate::kit::pictures", &["picture"]),
    ("crate::kit::place", &["Place"]),
    (
        "crate::kit::rest",
        &["Parts", "Request", "SignInToken", "path_part", "request"],
    ),
    ("crate::kit::secrets", &["Secrets"]),
    (
        "crate::kit::server",
        &["Engine", "Protection", "Server", "Servers", "TableName"],
    ),
    ("crate::kit::session", &["Places", "Session"]),
    (
        "crate::kit::source",
        &["Fields", "Row", "Source", "as_list", "pick"],
    ),
    ("crate::kit::sqlite", &["Kind", "Table"]),
    ("crate::kit::tiles", &["tiles"]),
    ("crate::kit::ui", &["Question", "Ui"]),
];

/// The functions a page calls by a short name. Nothing on a page may be called
/// the same, or it would hide them.
pub fn functions() -> impl Iterator<Item = &'static str> {
    let names = KNOWN.iter().flat_map(|(_, names)| names.iter().copied());
    names.filter(|name| name.starts_with(|c: char| c.is_ascii_lowercase()))
}

/// The names a file uses on their own: not after a `.` or `::`, not in a text
/// or a comment. For a name before `::` that is said as well.
fn words(code: &str) -> BTreeMap<&str, bool> {
    let mut found = BTreeMap::new();
    for line in code.lines() {
        let line = line.trim_start();
        if line.starts_with("//") {
            continue;
        }
        let mut quoted = false;
        let mut start = None;
        let mut before = ' ';
        let mut escaped = false;
        for (at, c) in line.char_indices().chain([(line.len(), ' ')]) {
            if quoted {
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' => quoted = false,
                    _ => {}
                }
                before = c;
                continue;
            }
            let word = c.is_alphanumeric() || c == '_';
            match (word, start) {
                (true, None) => start = Some((at, before)),
                (false, Some((from, before))) => {
                    if !matches!(before, '.' | ':' | '\'') {
                        let path = line[at..].starts_with("::");
                        *found.entry(&line[from..at]).or_insert(false) |= path;
                    }
                    start = None;
                }
                _ => {}
            }
            // `row: Customer` is a type, `Page::Home` is a path.
            before = match (c, before) {
                (' ', ':') => ' ',
                _ => c,
            };
            quoted = c == '"';
        }
    }
    found
}

/// The `use` lines for a file. `more` is what only this project has.
pub fn imports(code: &str, own: &str, more: &[(String, String)]) -> String {
    let words = words(code);
    let mut paths: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let mut defined: BTreeSet<&str> = BTreeSet::new();
    for line in code.lines() {
        let line = line.trim_start().trim_start_matches("pub ");
        for start in ["async fn ", "fn ", "struct ", "enum ", "const ", "mod "] {
            if let Some(rest) = line.strip_prefix(start) {
                let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
                defined.insert(&rest[..end.unwrap_or(rest.len())]);
            }
        }
    }
    for (path, names) in KNOWN {
        for name in *names {
            let Some(before_path) = words.get(name) else {
                continue;
            };
            if defined.contains(name) || *path == own {
                continue;
            }
            // `app` is both a function of silka and the usual parameter.
            if *name == "app" && !code.contains("app(\"") {
                continue;
            }
            let module = matches!(*name, "files" | "formula");
            let is_call = |name: &str| {
                code.contains(&format!("{name}(")) || code.contains(&format!("({name}"))
            };
            if module && !before_path
                || !module && name.starts_with(|c: char| c.is_ascii_lowercase()) && !is_call(name)
            {
                continue;
            }
            let name = if *name == "menu_item" {
                "item as menu_item"
            } else {
                name
            };
            paths.entry(path).or_default().insert(name.to_string());
        }
    }
    for (path, name) in more {
        // A type is used by its name, a module in front of what is in it.
        let is_module = name.starts_with(|c: char| c.is_ascii_lowercase());
        let used = words
            .get(name.as_str())
            .is_some_and(|path| *path == is_module);
        if used && own != "crate::pages" && path != own && !defined.contains(name.as_str()) {
            paths.entry(path).or_default().insert(name.clone());
        }
    }
    if code.contains(".resolve(") {
        paths
            .entry("silka::theme")
            .or_default()
            .insert("Token".into());
    }
    // `formula` as a module and what is in it are one line.
    let has_module = paths
        .get("crate::kit")
        .is_some_and(|names| names.contains("formula"));
    if let (true, Some(names)) = (has_module, paths.get_mut("crate::kit::formula")) {
        names.insert("self".into());
        if let Some(kit) = paths.get_mut("crate::kit") {
            kit.remove("formula");
        }
    }
    let line = |(path, names): (&&str, &BTreeSet<String>)| match *path {
        _ if names.is_empty() => String::new(),
        "silka::prelude" => "use silka::prelude::*;\n".to_string(),
        path => {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            match names.as_slice() {
                [one] => format!("use {path}::{one};\n"),
                names => format!("use {path}::{{{}}};\n", names.join(", ")),
            }
        }
    };
    let group = |ours: bool| -> String {
        let of = |entry: &(&&str, &BTreeSet<String>)| entry.0.starts_with("crate") == ours;
        paths.iter().filter(of).map(line).collect()
    };
    let (silka, own) = (group(false), group(true));
    let between = if silka.is_empty() || own.is_empty() {
        ""
    } else {
        "//~\n"
    };
    format!("{silka}{between}{own}")
}
