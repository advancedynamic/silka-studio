//! Silka Studio: build a desktop application by dragging components onto a
//! page.
//!
//! [`run`] opens the window. [`app`] and [`view`] are the same application
//! without one, which is how the tests use it. The parts:
//!
//! - [`studio`]: everything that is known while it runs; every change of the
//!   project goes through [`Studio::edit`].
//! - [`commands`]: every command, once, for menus, toolbar and shortcuts.
//! - [`files`]: projects on disk, recovery, and changes by other programs.
//! - `shell`, `start`, `palette`, `layers`, `pages`, `canvas`, `inspector`,
//!   `project`, `problems`: the parts of the window.
//! - [`actions`], [`formula_field`], [`data`]: what the application does and
//!   where its rows come from.
//! - [`assistant`]: changes from a description in plain words.
//! - [`preview`], [`build_dialog`], [`git`]: running, building and history.
//! - `kit`, `area`, `rows`, `popup`, `icons`: the controls they are made of.

pub mod actions;
mod area;
pub mod assistant;
pub mod build_dialog;
pub mod canvas;
pub mod commands;
pub mod data;
mod dialogs;
pub mod files;
pub mod formula_field;
pub mod git;
mod host;
mod icons;
mod inspector;
mod kit;
pub mod languages;
mod layers;
mod pages;
mod palette;
mod popup;
pub mod preview;
mod problems;
mod project;
mod rows;
pub mod settings;
mod shell;
mod sketch;
mod start;
pub mod studio;
mod window;

pub use dialogs::{Dialog, Panel};
pub use host::{Host, SystemClipboard, TextClipboard};
pub use shell::view;
pub use studio::{BottomTab, Device, LeftTab, Places, RightTab, Studio};
pub use window::{app, run};
