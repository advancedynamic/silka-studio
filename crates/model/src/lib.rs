//! The project document of Silka Studio: what an application consists of, and
//! everything that can be done with it without drawing it.
//!
//! See `docs/ARCHITECTURE.md`. This crate does not depend on silka, so the
//! packager and the export can use it on any computer.
//!
//! | Module | Job |
//! |---|---|
//! | [`document`] | the types of a project, and [`document::validate`] |
//! | [`catalog`](mod@catalog) | every component with its props, events and defaults |
//! | [`action`], [`source`], [`database`] | what happens, and where data comes from |
//! | [`formula`], [`names`] | the formula language, and which names exist where |
//! | [`language`] | the texts of a project in other languages |
//! | [`editor`] | changing a project, with undo |
//! | [`check`](mod@check) | mistakes the user can fix |
//! | [`import`] | data sources from descriptions, commands and tables |
//! | [`pages`] | a page to work with the records of a source |
//! | [`store`], [`pack`] | a project as a folder, and as one file |
//! | [`templates`] | projects to start from |

pub mod action;
pub mod catalog;
pub mod check;
pub mod database;
pub mod document;
pub mod editor;
pub mod formula;
pub mod import;
pub mod language;
pub mod names;
pub mod pack;
pub mod pages;
pub mod paths;
pub mod source;
pub mod sql;
pub mod store;
pub mod style;
pub mod templates;
mod value;
mod walk;

#[cfg(test)]
mod testing;

pub use action::{describe, describe_event, Action, FileFormat, Step, Tone};
pub use catalog::{
    catalog, component, Accepts, Column, ColumnAlign, ComponentSpec, EventSpec, PropSpec, Series,
};
pub use check::{check, check_folder, Place, Problem, Severity};
pub use database::*;
pub use document::*;
pub use editor::{Edit, EditError, EditOutcome, Editor, PageSettings, ProjectSettings};
pub use formula::{eval, eval_text, parse, Expr, FormulaError, Scope};
pub use language::{Language, Languages};
pub use source::*;
pub use store::{load, save, StoreError};
pub use walk::Spot;
