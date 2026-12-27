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
    "oauth",
    "pictures",
    "place",
    "rest",
    "secrets",
    "server",
    "session",
    "source",
    "sqlite",
    "steps",
    "tiles",
    "ui",
];

/// The folder `database`: what the runtime talks to a database server with, so
/// that both do the same. Only `model.rs` is another one here.
const DATABASE: &[(&str, &str)] = &[
    (
        "access",
        include_str!("../../runtime/src/data/database/access.rs"),
    ),
    (
        "cell",
        include_str!("../../runtime/src/data/database/cell.rs"),
    ),
    (
        "mod",
        include_str!("../../runtime/src/data/database/mod.rs"),
    ),
    ("model", include_str!("../support/database/model.rs")),
    (
        "mysql",
        include_str!("../../runtime/src/data/database/mysql.rs"),
    ),
    (
        "postgres",
        include_str!("../../runtime/src/data/database/postgres.rs"),
    ),
    (
        "problem",
        include_str!("../../runtime/src/data/database/problem.rs"),
    ),
    ("sql", include_str!("../../model/src/sql.rs")),
    (
        "sqlserver",
        include_str!("../../runtime/src/data/database/sqlserver.rs"),
    ),
    (
        "statement",
        include_str!("../../runtime/src/data/database/statement.rs"),
    ),
];

/// The files of the folder `database` as they are in an export.
pub fn database() -> Vec<(&'static str, String)> {
    let file = |(name, text): &(&'static str, &str)| {
        // Their tests need the rest of the runtime.
        let text = text
            .split("\n#[cfg(test)]\nmod tests {")
            .next()
            .unwrap_or(text);
        let text = match *name {
            "mod" => text
                .replace("\nmod model;\n", "\npub mod model;\n")
                .replace("\nmod sqlserver;\n", "\npub mod sql;\nmod sqlserver;\n"),
            "sql" => {
                let lines = text.lines().filter(|line| {
                    let line = line.trim_start();
                    !line.starts_with("#[serde") && !line.starts_with("use serde::")
                });
                let text: String = lines.map(|line| format!("{line}\n")).collect();
                text.replace(", Serialize, Deserialize)]", ")]")
                    .replace("\n\n\n", "\n\n")
                    .replace(
                        "crate::document::VariableKind",
                        "super::model::VariableKind",
                    )
                    .replace(" An exported\n//! application has a copy of this file.", "")
            }
            _ => text.to_string(),
        };
        (*name, text)
    };
    DATABASE.iter().map(file).collect()
}

/// The dependencies of the folder `database`.
pub const DATABASE_CRATES: &[&str] = &[
    "tokio",
    "tokio-postgres",
    "mysql_async",
    "tiberius",
    "futures-core",
    "tokio-util",
    "tokio-rustls",
    "rustls-platform-verifier",
    "rustls-native-certs",
];

/// A line of the dependencies of the runtime, so that the versions are the same.
pub fn dependency(name: &str) -> String {
    let start = format!("{name} = ");
    include_str!("../../runtime/Cargo.toml")
        .lines()
        .find(|line| line.starts_with(&start))
        .map(|line| format!("{line}\n"))
        .unwrap_or_default()
}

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

#[cfg(test)]
mod tests {
    #[test]
    fn the_folder_for_databases_stands_on_its_own() {
        let files = super::database();
        assert_eq!(files.len(), 10);
        for (name, text) in &files {
            for foreign in [
                "studio",
                "serde::",
                "#[serde",
                "cfg(test)",
                "crate::document",
            ] {
                assert!(!text.contains(foreign), "{name} has {foreign}");
            }
        }
        for name in ["tokio", "tiberius", "ureq"] {
            assert!(super::dependency(name).contains("version"), "{name}");
        }
    }
}
