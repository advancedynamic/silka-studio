//! The modules every exported application shares. They are ordinary Rust files
//! in `support/`, and are written into the export as they are.

macro_rules! modules {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../support/", $name, ".rs")))),*]
    };
}

pub const ALL: &[(&str, &str)] = modules![
    "controls",
    "data_list",
    "data_table",
    "files",
    "formula",
    "inputs",
    "kept",
    "memory",
    "names",
    "pictures",
    "place",
    "rest",
    "secrets",
    "session",
    "source",
    "sqlite",
    "steps",
    "tiles",
    "ui",
];

/// The modules this code uses, and the ones those use themselves.
pub fn needed(code: &[String]) -> Vec<(&'static str, &'static str)> {
    let mut found = vec![false; ALL.len()];
    for (at, (name, _)) in ALL.iter().enumerate() {
        found[at] = matches!(*name, "place" | "ui")
            || code.iter().any(|code| {
                code.contains(&format!("crate::kit::{name}"))
                    || code.contains("use crate::kit::{") && names_it(code, name)
            });
    }
    loop {
        let more: Vec<usize> = (0..ALL.len())
            .filter(|at| !found[*at])
            .filter(|at| {
                let name = ALL[*at].0;
                let mut used = (0..ALL.len())
                    .filter(|other| found[*other])
                    .map(|other| ALL[other].1);
                used.any(|text| {
                    text.contains(&format!("super::{name}"))
                        || text.contains(&format!("kit::{name}"))
                        || names_it(text, name)
                })
            })
            .collect();
        if more.is_empty() {
            break;
        }
        for at in more {
            found[at] = true;
        }
    }
    ALL.iter()
        .zip(found)
        .filter(|(_, found)| *found)
        .map(|(module, _)| *module)
        .collect()
}

/// `use crate::kit::{files, formula}` and `use super::{a, b}`.
fn names_it(code: &str, name: &str) -> bool {
    code.lines()
        .filter(|line| line.starts_with("use crate::kit::{") || line.starts_with("use super::{"))
        .any(|line| line.split(['{', '}', ',', ' ']).any(|part| part == name))
}
