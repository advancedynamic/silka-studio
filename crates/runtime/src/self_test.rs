//! `silka-player --self-test`: whether this program works on this computer,
//! without opening a window. The packaging checks every system with it.

use std::path::PathBuf;

use studio_model::source::TableSource;
use studio_model::{DataSource, Field, Node, Project, SourceKind, Value, VariableKind};

use crate::data::rest;
use crate::data::table::{Change, Database, Shape};
use crate::{player_view, player_with, LoadedProject, Services};

/// Runs every check, and names the one that fails.
pub fn run() -> Result<(), String> {
    database().map_err(|why| format!("The database does not work: {why}"))?;
    rest::check_tls().map_err(|why| format!("Protected connections do not work: {why}"))?;
    frame().map_err(|why| format!("Nothing can be drawn: {why}"))
}

fn source() -> DataSource {
    let mut source = DataSource::new(
        "notes",
        SourceKind::Table(TableSource {
            table: "notes".into(),
            ..TableSource::default()
        }),
    );
    source.fields = vec![Field::new("text", "Text", VariableKind::Text)];
    source
}

fn database() -> Result<(), String> {
    let shape = Shape::of(&source())?;
    let note = [("text".to_string(), Value::text("Hello"))].into();
    let worked = Database::new(None).work(&shape, Change::Create(note))?;
    match worked.record.field("text") {
        Some(Value::Text(text)) if text == "Hello" => Ok(()),
        _ => Err("a record did not come back.".into()),
    }
}

fn frame() -> Result<(), String> {
    let mut project = Project::new("Self test");
    let start = project.start_page.clone();
    let page = project
        .pages
        .iter_mut()
        .find(|page| page.id == start)
        .ok_or("the test project has no page.")?;
    let mut hello = Node::new("text");
    hello.id = "hello".into();
    hello.props.insert("text".into(), "{1 + 1} checks".into());
    page.root.children.push(hello);
    let loaded = LoadedProject {
        project,
        folder: PathBuf::new(),
    };
    let mut ui = player_with(loaded, Services::in_memory())
        .headless(player_view)
        .sized(640.0, 480.0);
    ui.frame();
    let drawn = ui.access_tree().find_label("2 checks").is_some();
    if drawn {
        Ok(())
    } else {
        Err("the text of the test page is missing.".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_computer_passes() {
        super::run().unwrap();
    }
}
