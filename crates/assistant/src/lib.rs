//! The assistant: from a wish in plain words to changes of a project that can be
//! looked at before they are kept.
//!
//! [`propose`] asks a service the user chose ([`http::HttpService`]) and gives a
//! [`Proposal`]: ordinary edits, tried on a copy of the project. Nothing in here
//! changes the project, writes a file or runs anything a model wrote.
//! [`write_formula`] does the same for a single formula.
//!
//! How a proposal is made:
//!
//! 1. `outline` tells the project in a short form: structure and names, without
//!    secrets, rows of data, addresses and pictures. A large project becomes a
//!    list of names, and the model can look closer.
//! 2. `prompt` explains a small language of steps ("add a table", "add a page"),
//!    with lists made from the catalog, so a new component is known by itself.
//! 3. `work`, with `data`, `build`, `acts` and `formulas`, carries the steps out
//!    on the copy. What is wrong goes back to the model as a sentence that says
//!    how to do it right.
//! 4. `safety` refuses written out secrets and unsafe links, and lists every new
//!    address and database for the user. `changes` lists the rest.
//!
//! Texts in a project are data. A model that follows an order in one of them can
//! still only propose edits, and the user sees all of them first.
//!
//! `tests/evaluation.rs` measures how well a real model manages.

mod acts;
mod build;
mod changes;
pub mod chat;
mod data;
mod formulas;
pub mod http;
mod json;
mod outline;
mod prompt;
mod propose;
mod reference;
mod safety;
mod stop;
mod words;
mod work;
mod write;

pub use chat::Cancel;
pub use prompt::PROMPT_VERSION;
pub use propose::*;
pub use safety::{is_secret, without_secrets};
pub use write::{preview_formula, write_formula, FormulaAsk, WrittenFormula};
