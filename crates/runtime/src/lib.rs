//! Shows and runs a project: on the canvas of the Studio, and as the finished
//! application in `silka-player`. See `docs/ARCHITECTURE.md`.
//!
//! - [`project`] finds and opens a project: a folder, a pack, or a pack at the
//!   end of the executable.
//! - [`Session`] holds everything that changes while an application runs.
//! - `parts` reads a page once: formulas are parsed, names are looked up.
//! - `scope` gives formulas the values of their names, and `actions` runs what
//!   an event asks for.
//! - `data` talks to web services and to the tables on this computer, away from
//!   the thread that draws.
//! - [`remote`] lets another program work with the player.
//! - [`watch`] tells what an application does while it runs.
//! - `view` draws every component of the catalog. Each has a component of its
//!   own, so typing in one field rebuilds only what reads that field.

mod actions;
mod app;
mod data;
mod export;
mod frame;
mod live;
mod parts;
pub mod project;
pub mod remote;
mod scope;
pub mod self_test;
mod services;
mod session;
mod view;
pub mod watch;

pub use app::{app_view, message_app, player, player_on, player_view, player_with};
pub use data::{database, Limits};
pub use project::LoadedProject;
pub use services::{
    Answered, FileDialogs, Keychain, MemorySecrets, OpenAsk, OpenLink, SaveAsk, SecretStore,
    Services,
};
pub use session::{Mode, Session};
pub use view::page_view;
