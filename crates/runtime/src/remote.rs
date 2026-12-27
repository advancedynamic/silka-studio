//! The player when another program works with it.
//!
//! Without a window, `silka-player <project> --headless` reads one command per
//! line and does with the application what a person would: click, type, look.
//! Nothing it is given is kept: keys and tables are gone when it ends. That is
//! how a project is tried out on a computer without a screen.
//!
//! With a window it only listens for `{"do": "reload"}`, from the Studio that
//! started it, and ends when the Studio does.

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value as Json};
use silka::core::input::{KeyCode, Modifiers, NamedKey};
use silka::paint::Point;
use silka::testing::{png, Headless, Simulator};
use silka::widgets::{active_fonts, active_images};
use silka::App;

use crate::watch::{self, Happening, Watch};
use crate::{player_on, player_view, LoadedProject, Services, Session};

/// Writes a line for whoever listens. Nobody may listen any more.
fn write(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Writes everything that happens, see [`watch`].
pub fn told() -> Watch {
    std::rc::Rc::new(|happening| write(&happening.line()))
}

/// Lets the Studio change the project while the application runs: `folder` is
/// read again when it says so.
pub fn follow(app: App, folder: Option<PathBuf>) -> App {
    write(&watch::hello(folder.is_some()));
    let orders: Arc<Mutex<VecDeque<Order>>> = Arc::default();
    let waiting = orders.clone();
    std::thread::spawn(move || {
        let wake = silka::platform::wake_notifier();
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            // A newer Studio may know more than this player.
            if let Ok(order) = serde_json::from_str(&line) {
                let mut waiting = waiting.lock().unwrap_or_else(PoisonError::into_inner);
                waiting.push_back(order);
                wake();
            }
        }
        // The Studio is gone, and nobody could close this window from there.
        std::process::exit(0);
    });
    app.before_frame(move |_, ui| {
        let order = orders
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_back();
        if let (Some(Order::Reload), Some(folder), Some(session)) =
            (order, &folder, ui.env::<Session>())
        {
            // The newest one has everything the earlier ones had.
            orders
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
            reload(&session, folder);
        }
    })
}

fn reload(session: &Session, folder: &Path) {
    match LoadedProject::open(folder) {
        Ok(project) => session.set_project(project),
        Err(why) => session.tell(|| Happening::Error {
            page: String::new(),
            node: String::new(),
            text: format!("The changes cannot be shown. {why}"),
        }),
    }
}

/// What the player is told to do.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Order {
    /// Shows the project as it is in its folder now.
    Reload,
    /// Clicks what has this label, as a screen reader would say it. Of several
    /// ones the last, which is the front one.
    Click { label: String },
    /// Replaces the text of the input with this label.
    Fill { label: String, text: String },
    /// Presses a key: `enter`, `escape`, `tab`, `space`, `up`, `down`.
    Key { key: String },
    /// Waits until this is on the screen.
    Wait {
        text: String,
        #[serde(default = "usual_wait")]
        seconds: f64,
    },
    /// Tells everything a screen reader could say.
    Look,
    /// Writes a picture of the window.
    Picture { file: PathBuf },
    /// Turns the wheel; a positive number goes down.
    Scroll { by: f32 },
}

fn usual_wait() -> f64 {
    20.0
}

/// Runs an application without a window until there are no more commands.
/// `false` when one of them could not be done.
pub fn headless(project: LoadedProject, page: Option<&str>) -> bool {
    let folder = project.folder.clone();
    let services = Services {
        watch: Some(told()),
        ..Services::in_memory()
    };
    let window = project.project.window.clone();
    write(&watch::hello(folder.is_dir()));
    let mut hands = Hands {
        ui: player_on(project, services, page)
            .test(player_view)
            .size(window.width as f32, window.height as f32),
        folder,
    };
    hands.rest();
    let mut fine = true;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let done = serde_json::from_str::<Order>(&line)
            .map_err(|error| format!("This is not a command: {error}"))
            .and_then(|order| hands.does(order));
        write(&watch::line(match done {
            Ok(answer) => answer,
            Err(why) => {
                fine = false;
                json!({"event": "failed", "text": why})
            }
        }));
    }
    fine
}

struct Hands {
    ui: Simulator,
    folder: PathBuf,
}

impl Hands {
    fn session(&self) -> Option<Session> {
        self.ui.ui().env::<Session>()
    }

    /// Until everything that was asked has answered and nothing moves.
    fn rest(&mut self) {
        for _ in 0..20 {
            self.ui.advance(3);
            self.ui.ui().tasks().wait_for_idle();
            self.ui.advance(3);
        }
        self.ui.advance(60);
    }

    /// Where something with this label is; an input when `input` says so.
    fn find(&self, label: &str, input: bool) -> Result<Point, String> {
        use silka::core::access::AccessRole;
        let tree = self.ui.access_tree();
        let found = tree.entries().iter().rev().find(|entry| {
            entry.node.label.as_deref() == Some(label)
                && (!input || entry.node.role == AccessRole::TextInput)
        });
        let Some(found) = found else {
            return Err(format!("There is no “{label}” on the screen."));
        };
        // Near the start: a number field has its buttons at the end.
        let (area, middle) = (found.bounds, found.bounds.center());
        let at = Point::new(middle.x.min(area.origin.x + 16.0), middle.y);
        let size = self.ui.viewport();
        if at.x < 0.0 || at.y < 0.0 || at.x > size.width || at.y > size.height {
            return Err(format!(
                "“{label}” is outside of the window. Scroll to it first."
            ));
        }
        Ok(at)
    }

    fn does(&mut self, order: Order) -> Result<Json, String> {
        match order {
            Order::Reload => {
                let session = self.session().ok_or("Nothing runs.")?;
                reload(&session, &self.folder);
            }
            Order::Click { label } => {
                let at = self.find(&label, false)?;
                self.ui.click(at);
            }
            Order::Fill { label, text } => {
                let at = self.find(&label, true)?;
                self.ui.click(at);
                self.rest();
                let command = if cfg!(target_os = "macos") {
                    Modifiers::META
                } else {
                    Modifiers::CONTROL
                };
                self.ui.set_modifiers(command);
                self.ui.key_code(KeyCode::Character('a'));
                self.ui.set_modifiers(Modifiers::NONE);
                self.ui.key(NamedKey::Backspace);
                self.ui.type_text(&text);
            }
            Order::Key { key } => {
                let key = match key.to_lowercase().as_str() {
                    "enter" => NamedKey::Enter,
                    "escape" => NamedKey::Escape,
                    "tab" => NamedKey::Tab,
                    "space" => NamedKey::Space,
                    "up" => NamedKey::ArrowUp,
                    "down" => NamedKey::ArrowDown,
                    _ => return Err(format!("There is no key “{key}”.")),
                };
                self.ui.key(key);
            }
            Order::Wait { text, seconds } => {
                let until = Duration::from_secs_f64(seconds.clamp(0.0, 600.0));
                let started = std::time::Instant::now();
                loop {
                    self.rest();
                    if self.ui.access_dump().contains(&text) {
                        break;
                    }
                    if started.elapsed() > until {
                        return Err(format!("“{text}” did not appear."));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            Order::Look => {
                self.rest();
                // Lines without a text are only the boxes around the others.
                let seen: Vec<String> = self
                    .ui
                    .access_dump()
                    .lines()
                    .filter(|line| line.contains('"'))
                    .map(|line| line.trim().to_string())
                    .collect();
                return Ok(json!({"event": "look", "seen": seen}));
            }
            Order::Picture { file } => self.picture(&file)?,
            Order::Scroll { by } => {
                let size = self.ui.viewport();
                self.ui
                    .move_to(Point::new(size.width * 0.6, size.height * 0.5));
                self.ui.scroll_by(0.0, -by);
            }
        }
        self.rest();
        Ok(json!({"event": "done"}))
    }

    fn picture(&mut self, file: &Path) -> Result<(), String> {
        const SCALE: f32 = 2.0;
        let mut gpu = Headless::try_new()
            .ok_or("Pictures need a graphics card, and this computer has none.")?;
        active_fonts().set_scale_factor(SCALE);
        active_images().set_scale_factor(SCALE);
        self.ui.advance(1);
        let size = self.ui.viewport();
        let shot = active_fonts().with(|fonts| {
            active_images().with(|images| {
                gpu.capture_with_sources(self.ui.scene(), size, SCALE.into(), fonts, images)
            })
        });
        std::fs::write(file, png::encode(&shot))
            .map_err(|error| format!("The picture cannot be saved: {error}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_lines_of_json() {
        let read = |text: &str| serde_json::from_str::<Order>(text);
        assert_eq!(read(r#"{"do": "reload"}"#).unwrap(), Order::Reload);
        assert_eq!(
            read(r#"{"do": "wait", "text": "Ready"}"#).unwrap(),
            Order::Wait {
                text: "Ready".into(),
                seconds: 20.0
            }
        );
        assert!(read(r#"{"do": "format the disk"}"#).is_err());
    }
}
