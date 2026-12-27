//! Takes passwords, tokens and keys out of the pages, the variables and
//! the databases before any code is made from them. Web services do the same for
//! themselves, because there the exported application can ask for what is missing.

use serde_json::{Map, Value as Json};
use studio_model::{DatabaseSource, Project, SourceKind, Value};

use crate::plan::is_secret;
use crate::Todo;

const LEFT_OUT: &str = "A password, token or key is written here. The export leaves it empty.";

/// The same project without the secrets named above, and where they were.
pub fn without_secrets(project: &Project) -> (Project, Vec<Todo>) {
    let mut clean = project.clone();
    let mut todos = Vec::new();
    for page in &mut clean.pages {
        let Ok(mut json) = serde_json::to_value(&*page) else {
            continue;
        };
        let mut search = Search {
            page: page.name.clone(),
            place: page.name.clone(),
            found: Vec::new(),
        };
        search.value("", &mut json);
        if search.found.is_empty() {
            continue;
        }
        if let Ok(changed) = serde_json::from_value(json) {
            *page = changed;
            todos.append(&mut search.found);
        }
    }
    for variable in &mut clean.variables {
        let Ok(mut json) = serde_json::to_value(&variable.initial) else {
            continue;
        };
        let mut search = Search {
            page: String::new(),
            place: variable.name.clone(),
            found: Vec::new(),
        };
        search.value(&variable.name, &mut json);
        if search.found.is_empty() {
            continue;
        }
        if let Ok(changed) = serde_json::from_value(json) {
            variable.initial = changed;
            todos.append(&mut search.found);
        }
    }
    for source in &mut clean.sources {
        if let SourceKind::Database(base) = &mut source.kind {
            let mut search = Search {
                page: String::new(),
                place: source.name.clone(),
                found: Vec::new(),
            };
            search.database(base);
            todos.append(&mut search.found);
        }
    }
    if let Some(sign_in) = &mut clean.sign_in {
        let mut search = Search {
            page: String::new(),
            place: "Sign-in".into(),
            found: Vec::new(),
        };
        search.text("", false, &mut sign_in.prefix);
        todos.append(&mut search.found);
    }
    (clean, todos)
}

struct Search {
    page: String,
    place: String,
    found: Vec<Todo>,
}

impl Search {
    fn database(&mut self, base: &mut DatabaseSource) {
        if is_secret("", &Value::Text(base.password.clone())) {
            // The application asks for the password under this name.
            base.password = "database password".into();
            self.report();
        }
        // `user:password@server?password=…`, copied from another program.
        for part in [&mut base.host, &mut base.database] {
            let after = part.rsplit('@').next().unwrap_or_default();
            let only = after.split(['?', ';']).next().unwrap_or_default();
            if only != part.as_str() {
                *part = only.to_string();
                self.report();
            }
            self.text("", false, part);
        }
        for query in &mut base.queries {
            let split = |c: char| c.is_whitespace() || "'\"`(),;=".contains(c);
            let words: Vec<String> = query
                .sql
                .split(split)
                .filter(|word| is_secret("", &Value::Text(word.to_string())))
                .map(str::to_string)
                .collect();
            for word in words {
                query.sql = query.sql.replace(&word, "");
                self.report();
            }
            for one in &mut query.parameters {
                let Ok(mut json) = serde_json::to_value(&one.value) else {
                    continue;
                };
                self.value(&one.name, &mut json);
                if let Ok(value) = serde_json::from_value(json) {
                    one.value = value;
                }
            }
        }
    }

    fn value(&mut self, name: &str, json: &mut Json) {
        match json {
            Json::String(text) => self.text(name, false, text),
            Json::Array(items) => items.iter_mut().for_each(|item| self.value(name, item)),
            Json::Object(fields) => self.fields(name, fields),
            _ => {}
        }
    }

    fn fields(&mut self, name: &str, fields: &mut Map<String, Json>) {
        let text = |key: &str| fields.get(key).and_then(Json::as_str).map(str::to_string);
        let component = text("kind").and(text("name"));
        let variable = text("do").and(text("variable"));
        let outside = self.place.clone();
        if let Some(component) = component {
            self.place = format!("{} / {component}", self.page);
        }
        let starts_with_password = text("kind").as_deref() == Some("text_field")
            && fields
                .get("props")
                .is_some_and(|props| props["mode"] == "password");
        if starts_with_password {
            if let Some(Json::String(start)) =
                fields.get_mut("props").and_then(|p| p.get_mut("value"))
            {
                if !start.is_empty() && !start.contains('{') {
                    start.clear();
                    self.report();
                }
            }
        }
        for (key, value) in fields.iter_mut() {
            match (key.as_str(), &variable, value) {
                // A formula is named after what it is for.
                ("$formula", _, Json::String(formula)) => self.text(name, true, formula),
                ("value", Some(variable), value) => self.value(variable, value),
                (key, _, value) => self.value(key, value),
            }
        }
        self.place = outside;
    }

    fn text(&mut self, name: &str, formula: bool, text: &mut String) {
        let secret = |name: &str, text: &str| is_secret(name, &Value::Text(text.into()));
        let written = match formula {
            // Only a formula that is nothing but a text gives the secret away.
            true => text
                .trim()
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"')),
            false => Some(text.as_str()),
        };
        if written.is_some_and(|written| !written.contains('"') && secret(name, written)) {
            *text = if formula {
                "\"\"".into()
            } else {
                String::new()
            };
            self.report();
            return;
        }
        let split = |c: char| c.is_whitespace() || "\"'{}()".contains(c);
        let words: Vec<String> = text
            .split(split)
            .filter(|word| secret("", word))
            .map(str::to_string)
            .collect();
        for word in words {
            *text = text.replace(&word, "");
            self.report();
        }
    }

    fn report(&mut self) {
        let todo = Todo {
            place: self.place.clone(),
            message: LEFT_OUT.into(),
        };
        if !self.found.contains(&todo) {
            self.found.push(todo);
        }
    }
}
