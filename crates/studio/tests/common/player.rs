//! The real player without a window, told what to do line by line.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Builds the player of this workspace, unless it is there already.
pub fn built_player() -> PathBuf {
    let built = Command::new(env!("CARGO"))
        .args(["build", "-p", "studio-runtime", "--bin", "silka-player"])
        .status()
        .unwrap();
    assert!(built.success());
    let own = std::env::current_exe().unwrap();
    // How deep a test program lies below the folder of the profile differs
    // between versions of Cargo.
    own.ancestors()
        .map(|folder| folder.join("silka-player"))
        .find(|program| program.is_file())
        .expect("the player lies above the test")
}

pub struct Player {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Player {
    pub fn start(command: &mut Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn answer(&mut self, order: &serde_json::Value) -> serde_json::Value {
        writeln!(self.input, "{order}").unwrap();
        loop {
            let mut line = String::new();
            let read = self.output.read_line(&mut line).unwrap();
            assert!(read > 0, "the player ended at {order}");
            let Some(event) = line.strip_prefix("silka-run ") else {
                continue;
            };
            let event: serde_json::Value = serde_json::from_str(event).unwrap();
            if matches!(event["event"].as_str(), Some("done" | "failed" | "look")) {
                return event;
            }
        }
    }

    /// Everything that can be read in the window.
    pub fn look(&mut self) -> String {
        let answer = self.answer(&serde_json::json!({"do": "look"}));
        let lines = answer["seen"].as_array().unwrap().iter();
        let lines: Vec<_> = lines.filter_map(|line| line.as_str()).collect();
        lines.join("\n")
    }

    pub fn does(&mut self, order: serde_json::Value) {
        let answer = self.answer(&order);
        if answer["event"] != "done" {
            panic!("{order}: {}\n{}", answer["text"], self.look());
        }
    }

    pub fn click(&mut self, label: &str) {
        self.does(serde_json::json!({"do": "click", "label": label}));
    }

    pub fn fill(&mut self, label: &str, text: &str) {
        self.does(serde_json::json!({"do": "fill", "label": label, "text": text}));
    }

    pub fn wait(&mut self, text: &str) {
        self.does(serde_json::json!({"do": "wait", "text": text}));
    }

    /// In the folder of the pictures, when there is one.
    pub fn picture(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("STUDIO_PICTURES") {
            let file = PathBuf::from(folder).join(format!("{name}.png"));
            self.does(serde_json::json!({"do": "picture", "file": file}));
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
