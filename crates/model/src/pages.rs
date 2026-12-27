//! A page to work with the records of a data source: a table with a search,
//! and a dialog to add and change them. Made of ordinary components, so that
//! everything about it can be changed afterwards.

use std::collections::{BTreeMap, HashSet};

use crate::action::{Action, Step, Tone};
use crate::catalog::{Column, ColumnAlign};
use crate::database::DatabaseSource;
use crate::document::{
    Align, Edges, Formula, Justify, Node, Page, PageId, Project, Record, Size, Value, VariableKind,
};
use crate::editor::{Edit, PageSettings, ProjectSettings};
use crate::formula::field_path;
use crate::import::titled;
use crate::names::{free_name, singular};
use crate::source::{DataSource, Field, Purpose, SignIn, SourceKind};
use crate::templates::{clickable, finished, header, id, input, message, named, row, table};

/// Columns that fit next to each other. The others can be added by hand.
const COLUMNS: usize = 7;

/// What a source lets people do with its records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rights {
    create: bool,
    update: bool,
    delete: bool,
}

fn rights(source: &DataSource) -> Option<Rights> {
    let all = |yes| Rights {
        create: yes,
        update: yes,
        delete: yes,
    };
    Some(match &source.kind {
        SourceKind::Rest(rest) => {
            rest.operation_for(Purpose::List)?;
            Rights {
                create: rest.operation_for(Purpose::Create).is_some(),
                update: rest.operation_for(Purpose::Update).is_some(),
                delete: rest.operation_for(Purpose::Delete).is_some(),
            }
        }
        SourceKind::Database(DatabaseSource {
            table, read_only, ..
        }) => {
            if table.is_empty() {
                source_query(source)?;
                all(false)
            } else {
                Rights {
                    create: !read_only,
                    ..all(!read_only && !source.key_field.is_empty())
                }
            }
        }
        SourceKind::Table(_) | SourceKind::Sample(_) => all(true),
    })
}

fn source_query(source: &DataSource) -> Option<()> {
    match &source.kind {
        SourceKind::Database(base) => base.list_query().map(|_| ()),
        _ => None,
    }
}

/// The edits that add a page for the records of a source, to be applied as
/// one step with [`crate::editor::Editor::apply_all`]. The page has a table
/// with a search and, as far as the source allows it, buttons and a dialog to
/// add, change and delete. The error is a sentence for the user.
pub fn page_for(project: &Project, source: &str) -> Result<Vec<Edit>, String> {
    let source = project
        .source(source)
        .ok_or_else(|| format!("There is no data source “{source}”."))?;
    let rights = rights(source).ok_or_else(|| {
        format!(
            "“{}” has nothing that gives a list, so there is nothing to show in a table.",
            source.name
        )
    })?;
    let page = Maker::new(project, source, rights).page();
    Ok(vec![Edit::AddPage { page, index: None }])
}

/// An id no page has yet.
fn free_page(project: &Project, wanted: &str) -> PageId {
    let used = |id: &str| project.pages.iter().any(|page| page.id == *id);
    let wanted = free_name(wanted, &|_| false).replace('_', "-");
    let mut page = wanted.clone();
    let mut number = 2;
    while used(&page) {
        page = format!("{wanted}-{number}");
        number += 1;
    }
    page
}

/// The edits that add a page for signing in and put all other pages behind it,
/// to be applied as one step. `inputs` are what the request for signing in
/// wants to be given; nothing with [`crate::OAuth`], where the browser asks.
pub fn page_for_sign_in(project: &Project, inputs: &[String]) -> Vec<Edit> {
    let Some(sign_in) = &project.sign_in else {
        return Vec::new();
    };
    let mut taken: HashSet<String> = project
        .variables
        .iter()
        .map(|variable| variable.name.clone())
        .chain(project.sources.iter().map(|source| source.name.clone()))
        .collect();
    let mut name = |wanted: &str| {
        let name = free_name(wanted, &|name| taken.contains(name));
        taken.insert(name.clone());
        name
    };
    let page_id = free_page(project, "sign_in");
    let (form, button, stay) = (name("sign_in_form"), name("sign_in_button"), name("stay"));
    let form_id = id(&page_id, &form);
    let fields: Vec<(String, String)> = inputs
        .iter()
        .map(|input| (input.clone(), name(input)))
        .collect();
    let mut steps: Vec<Action> = vec![
        Step::ValidateForm {
            form: Some(form_id.clone()),
        }
        .into(),
        Action::new(Step::SignIn {
            input: fields
                .iter()
                .map(|(input, name)| (input.clone(), Value::formula(format!("{name}.value"))))
                .collect(),
            stay: Value::formula(format!("{stay}.value")),
        })
        .or_else(vec![message(
            "Signing in did not work: {result}",
            Tone::Error,
        )]),
        Step::ClearForm {
            form: Some(form_id),
        }
        .into(),
    ];
    steps.push(
        Step::GoToPage {
            page: project.start_page.clone(),
        }
        .into(),
    );
    let last = fields.len().saturating_sub(1);
    let mut children: Vec<Node> = fields
        .iter()
        .enumerate()
        .map(|(i, (wanted, name))| {
            let small = wanted.to_lowercase();
            let mode = if ["pass", "pin", "secret"].iter().any(|w| small.contains(w)) {
                "password"
            } else if small.contains("mail") {
                "email"
            } else {
                "text"
            };
            let mut field = input(
                "text_field",
                name,
                &titled(wanted),
                [("mode", mode.into()), ("required", true.into())],
            );
            if i == last {
                field.events.insert("submit".into(), steps.clone());
            }
            field
        })
        .collect();
    children.push(input("checkbox", &stay, "Stay signed in", []));
    let mut button = clickable(
        named("button", &button, [("label", "Sign in".into())]),
        steps,
    );
    button.layout.width = Size::Fill;
    children.push(button);
    let subtitle = "Sign in to continue.";
    let mut card = named(
        "card",
        &form,
        [
            ("title", Value::from(project.name.as_str())),
            ("subtitle", subtitle.into()),
        ],
    );
    card.layout.width = Size::Fill;
    card.layout.max_width = Some(400.0);
    card.layout.padding = Edges::all(6.0);
    card.layout.gap = 4.0;
    card.children = children;

    let mut page = Page::new(page_id.clone(), "Sign in");
    page.icon = Some("user".into());
    page.in_menu = false;
    page.root.layout.align = Align::Center;
    page.root.layout.justify = Justify::Center;
    page.root.children = vec![card];
    let page = finished(page, project);

    let mut settings = ProjectSettings::of(project);
    settings.sign_in = Some(SignIn {
        page: page_id,
        ..sign_in.clone()
    });
    let mut edits = vec![Edit::AddPage { page, index: None }];
    if !can_sign_out(project) {
        edits.push(Edit::AddPage {
            page: page_to_sign_out(project),
            index: None,
        });
    }
    edits.push(Edit::UpdateProject {
        settings: Box::new(settings),
    });
    for page in project.pages.iter().filter(|page| !page.needs_sign_in) {
        let mut settings = PageSettings::of(page);
        settings.needs_sign_in = true;
        edits.push(Edit::UpdatePage {
            page: page.id.clone(),
            settings,
        });
    }
    edits
}

/// Whether some action of the project signs the user out.
fn can_sign_out(project: &Project) -> bool {
    let mut found = false;
    let mut look = |actions: &[Action]| {
        for action in actions {
            action.walk(&mut |one| found |= matches!(one.step, Step::SignOut));
        }
    };
    for page in &project.pages {
        look(&page.on_open);
        page.root
            .walk(&mut |node| node.events.values().for_each(|actions| look(actions)));
    }
    found
}

/// A page that says who is signed in, with a button to sign out.
fn page_to_sign_out(project: &Project) -> Page {
    let mut page = Page::new(free_page(project, "account"), "Account");
    page.icon = Some("user".into());
    page.needs_sign_in = true;
    let mut card = named(
        "card",
        "",
        [
            ("title", "Hello {DEFAULT(user.name, \"there\")}".into()),
            ("subtitle", "You are signed in.".into()),
        ],
    );
    card.layout.width = Size::Fill;
    card.layout.max_width = Some(480.0);
    card.layout.padding = Edges::all(6.0);
    card.layout.gap = 4.0;
    let look = [
        ("label", Value::from("Sign out")),
        ("variant", "secondary".into()),
    ];
    card.children = vec![clickable(
        named("button", "", look),
        vec![Step::SignOut.into()],
    )];
    page.root.children = vec![card];
    finished(page, project)
}

struct Maker<'a> {
    project: &'a Project,
    source: &'a DataSource,
    rights: Rights,
    page: PageId,
    taken: HashSet<String>,
    /// How one record is called: `customer`.
    one: String,
    many: String,
}

/// A field with the name of its input.
struct Entry<'a> {
    field: &'a Field,
    input: String,
    /// The key, which is only entered for a new record.
    is_key: bool,
}

impl<'a> Maker<'a> {
    fn new(project: &'a Project, source: &'a DataSource, rights: Rights) -> Self {
        let many = titled(&source.name);
        let one = singular(&source.name);
        let one = if one == source.name {
            "record".to_string()
        } else {
            titled(&one).to_lowercase()
        };
        let page = free_page(project, &source.name);
        let taken = project
            .variables
            .iter()
            .map(|variable| variable.name.clone())
            .chain(project.sources.iter().map(|source| source.name.clone()))
            .collect();
        Self {
            project,
            source,
            rights,
            page,
            taken,
            one,
            many,
        }
    }

    fn name(&mut self, wanted: &str) -> String {
        let name = free_name(wanted, &|name| self.taken.contains(name));
        self.taken.insert(name.clone());
        name
    }

    fn fields(&self) -> Vec<Field> {
        if !self.source.fields.is_empty() {
            return self.source.fields.clone();
        }
        // Without a list the example rows say what there is.
        let rows = self.source.design_rows();
        let Some(first) = rows.first() else {
            return Vec::new();
        };
        first
            .iter()
            .filter(|(name, _)| **name != self.source.key_field)
            .map(|(name, value)| {
                let kind = match value {
                    Value::Number(_) => VariableKind::Number,
                    Value::Bool(_) => VariableKind::YesNo,
                    Value::List(_) => VariableKind::List,
                    Value::Record(_) => VariableKind::Record,
                    Value::Text(text) if crate::formula::is_date(text) => VariableKind::Date,
                    _ => VariableKind::Text,
                };
                let mut field = Field::new(name, titled(name), kind);
                field.with_time = has_time(rows, name);
                field
            })
            .collect()
    }

    fn page(mut self) -> Page {
        let source = self.source.name.clone();
        let fields = self.fields();
        let selected = format!("{source}.selected");
        let has_selection = || Some(Formula::new(format!("NOT(EMPTY({selected}))")));

        let search = self.name("search");
        let grid = self.name(&format!("{source}_table"));
        let dialog = self.name(&format!("{}_dialog", self.one));
        let dialog_id = id(&self.page, &dialog);
        let entries: Vec<Entry> = fields
            .iter()
            .filter(|field| {
                !field.automatic && !matches!(field.kind, VariableKind::List | VariableKind::Record)
            })
            .map(|field| Entry {
                input: self.name(&format!("{}_input", field.name)),
                is_key: field.name == self.source.key_field,
                field,
            })
            .collect();
        let has_form = !entries.is_empty() && (self.rights.create || self.rights.update);
        // Without a key only a new one can be written in the form.
        let can_edit = has_form && self.rights.update && entries.iter().any(|one| !one.is_key);
        let can_add = has_form && self.rights.create;
        let open = |clear: bool| -> Vec<Action> {
            let mut steps = Vec::new();
            if clear {
                // With nothing selected the form is empty, and saving adds.
                steps.push(Step::SelectRecord {
                    source: source.clone(),
                    record: Value::Empty,
                });
            }
            steps.push(Step::ClearForm {
                form: Some(dialog_id.clone()),
            });
            steps.push(Step::OpenDialog {
                dialog: dialog_id.clone(),
            });
            steps.into_iter().map(Action::from).collect()
        };

        let mut controls = Vec::new();
        let mut find = input(
            "text_field",
            &search,
            "Search",
            [
                ("mode", "search".into()),
                (
                    "placeholder",
                    format!("Search {}", self.many.to_lowercase()).into(),
                ),
            ],
        );
        find.layout.width = Size::Fixed(260.0);
        controls.push(find);
        if can_add {
            let label = format!("New {}", self.one);
            let props = [("label", Value::from(label)), ("icon", "plus".into())];
            let name = self.name("new_button");
            controls.push(clickable(named("button", &name, props), open(true)));
        }

        let mut list = table(
            &grid,
            &source,
            &self.columns(&fields),
            &format!("No {} found", self.many.to_lowercase()),
        );
        list.props
            .insert("search".into(), Value::formula(format!("{search}.value")));
        list.props.insert("page_size".into(), 50.into());
        list.layout.height = Size::Fill;
        if can_edit {
            list.events.insert("open".into(), open(false));
        }

        let mut buttons = Vec::new();
        if can_edit {
            let props = [
                ("label", Value::from("Edit")),
                ("variant", "secondary".into()),
            ];
            let name = self.name("edit_button");
            let mut edit = clickable(named("button", &name, props), open(false));
            edit.enabled_when = has_selection();
            buttons.push(edit);
        }
        if self.rights.delete {
            buttons.push(self.delete_button(&fields, &selected, has_selection()));
        }
        if matches!(
            self.source.kind,
            SourceKind::Rest(_) | SourceKind::Database(_)
        ) {
            let props = [
                ("label", Value::from("Load again")),
                ("variant", "secondary".into()),
            ];
            let name = self.name("load_button");
            let step = Step::Refresh {
                source: source.clone(),
            };
            buttons.push(clickable(named("button", &name, props), vec![step.into()]));
        }

        let mut page = Page::new(self.page.clone(), &self.many);
        page.root.children = vec![header(&self.many, controls), list];
        if let Some(title) = page.root.children[0].children.first_mut() {
            title.name = self.name("title");
        }
        page.root.children[0].name = self.name("header");
        if !buttons.is_empty() {
            let name = self.name("row_buttons");
            page.root.children.push(row(&name, Justify::Start, buttons));
        }
        if can_add || can_edit {
            let form = self.form(&dialog, &dialog_id, &entries, &selected, can_add, can_edit);
            page.root.children.push(form);
        }
        page.needs_sign_in = self.needs_sign_in();
        finished(page, self.project)
    }

    /// Once people sign in, a page with data is safer behind it than open.
    fn needs_sign_in(&self) -> bool {
        self.project.sign_in.is_some()
    }

    fn columns(&self, fields: &[Field]) -> Vec<Column> {
        let key = &self.source.key_field;
        let listed = fields.iter().any(|field| field.name == *key);
        let own_key =
            (!key.is_empty() && !listed).then(|| Field::new(key, titled(key), VariableKind::Text));
        // The key helps when there is little else to see.
        let own_key = own_key.filter(|_| fields.len() < COLUMNS);
        let mut columns: Vec<Column> = own_key
            .iter()
            .chain(fields)
            .filter(|field| !matches!(field.kind, VariableKind::List | VariableKind::Record))
            .take(COLUMNS)
            .map(|field| {
                let title = match field.title.is_empty() {
                    true => titled(&field.name),
                    false => field.title.clone(),
                };
                let mut column = Column::new(&field.name, title);
                match field.kind {
                    VariableKind::Date if field.with_time => {
                        column.format = "date and time".into();
                        column.width = Some(160.0);
                    }
                    VariableKind::Date => column.format = "date".into(),
                    VariableKind::Number => column.align = ColumnAlign::End,
                    _ => {}
                }
                if field.name.contains('.') {
                    // The table would look for a field inside of a field.
                    column.value = Some(Formula::new(field_path("item", &field.name)));
                }
                column
            })
            .collect();
        if own_key.is_some() {
            if let Some(first) = columns.first_mut() {
                first.width = Some(90.0);
            }
        }
        columns
    }

    fn delete_button(&mut self, fields: &[Field], selected: &str, when: Option<Formula>) -> Node {
        let named_by = fields.iter().find(|field| {
            let name = field.name.to_lowercase();
            field.kind == VariableKind::Text && (name.contains("name") || name.contains("title"))
        });
        let title = match named_by {
            Some(field) => format!("Delete {{{}}}?", field_path(selected, &field.name)),
            None => format!("Delete this {}?", self.one),
        };
        let name = self.name("delete_button");
        let mut delete = clickable(
            named(
                "button",
                &name,
                [
                    ("label", Value::from("Delete")),
                    ("icon", "trash".into()),
                    ("variant", "destructive".into()),
                ],
            ),
            vec![Step::Confirm {
                title: title.into(),
                text: "This cannot be undone.".into(),
                confirm_label: "Delete".into(),
                cancel_label: "Keep".into(),
                danger: true,
                then: vec![
                    Step::DeleteRecord {
                        source: self.source.name.clone(),
                        key: Value::formula(field_path(selected, &self.source.key_field)),
                    }
                    .into(),
                    message(&format!("The {} was deleted.", self.one), Tone::Success),
                ],
                otherwise: Vec::new(),
            }
            .into()],
        );
        delete.enabled_when = when;
        delete
    }

    fn form(
        &mut self,
        dialog: &str,
        dialog_id: &str,
        entries: &[Entry],
        selected: &str,
        can_add: bool,
        can_edit: bool,
    ) -> Node {
        let source = &self.source.name;
        let is_new = format!("EMPTY({selected})");
        let values = |with_key: bool| -> BTreeMap<String, Value> {
            entries
                .iter()
                .filter(|one| with_key || !one.is_key)
                .map(|one| (one.field.name.clone(), self.sent(one)))
                .collect()
        };
        let create = || Step::CreateRecord {
            source: source.clone(),
            values: values(true),
        };
        let update = || Step::UpdateRecord {
            source: source.clone(),
            key: Value::formula(field_path(selected, &self.source.key_field)),
            values: values(false),
        };
        let write = match (can_add, can_edit) {
            (true, true) => Step::If {
                when: Formula::new(is_new.clone()),
                then: vec![create().into()],
                otherwise: vec![update().into()],
            },
            (true, false) => create(),
            _ => update(),
        };
        let save = vec![
            Step::ValidateForm {
                form: Some(dialog_id.into()),
            }
            .into(),
            write.into(),
            Step::CloseDialog {
                dialog: Some(dialog_id.into()),
            }
            .into(),
            message(&format!("The {} was saved.", self.one), Tone::Success),
        ];
        let title = match (can_add, can_edit) {
            (true, true) => format!(
                "{{IF({is_new}, \"New {one}\", \"Edit {one}\")}}",
                one = self.one
            ),
            (true, false) => format!("New {}", self.one),
            _ => format!("Edit {}", self.one),
        };
        let mut children: Vec<Node> = entries
            .iter()
            .map(|one| self.input_of(one, selected, &is_new))
            .collect();
        let cancel = [
            ("label", Value::from("Cancel")),
            ("variant", "secondary".into()),
        ];
        let close = Step::CloseDialog {
            dialog: Some(dialog_id.into()),
        };
        let names = ["form_buttons", "cancel_button", "save_button"].map(|name| self.name(name));
        children.push(row(
            &names[0],
            Justify::End,
            vec![
                clickable(named("button", &names[1], cancel), vec![close.into()]),
                clickable(named("button", &names[2], [("label", "Save".into())]), save),
            ],
        ));
        let mut node = named("dialog", dialog, [("title", title.into())]);
        node.layout.gap = 4.0;
        node.children = children;
        node
    }

    /// What is sent for a field. An empty text in a database is not the same
    /// as nothing, and nobody means the first.
    fn sent(&self, one: &Entry) -> Value {
        let value = format!("{}.value", one.input);
        let can_be_nothing = matches!(self.source.kind, SourceKind::Database(_))
            && !one.field.required
            && one.field.kind == VariableKind::Text;
        Value::formula(if can_be_nothing {
            format!("IF(EMPTY({value}), EMPTY, {value})")
        } else {
            value
        })
    }

    fn input_of(&self, one: &Entry, selected: &str, is_new: &str) -> Node {
        let field = one.field;
        let small = field.name.to_lowercase();
        let is_long = ["description", "notes", "comment", "message", "remarks"]
            .iter()
            .any(|word| small.contains(word));
        let kind = match field.kind {
            VariableKind::Number => "number_field",
            VariableKind::YesNo => "checkbox",
            // A calendar would lose the time.
            VariableKind::Date if !field.with_time => "date_picker",
            _ if is_long => "text_area",
            _ => "text_field",
        };
        let label = match field.title.is_empty() {
            true => titled(&field.name),
            false => field.title.clone(),
        };
        let mut props: Vec<(&str, Value)> =
            vec![("value", Value::formula(field_path(selected, &field.name)))];
        // A box that has to be ticked would be something else.
        if field.required && kind != "checkbox" {
            props.push(("required", true.into()));
        }
        if kind == "text_field" && small.split(['_', ' ']).any(|word| word == "email") {
            props.push(("mode", "email".into()));
        }
        if field.with_time {
            props.push(("placeholder", "2026-12-31 14:30".into()));
        }
        let mut node = input(kind, &one.input, &label, props);
        if one.is_key {
            node.enabled_when = Some(Formula::new(is_new));
        }
        node
    }
}

fn has_time(rows: &[Record], name: &str) -> bool {
    rows.iter()
        .any(|row| matches!(row.get(name), Some(Value::Text(text)) if text.len() > 10))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{check, Severity};
    use crate::database::{ColumnInfo, DatabaseEngine, TableInfo};
    use crate::editor::Editor;
    use crate::import;
    use crate::templates;

    fn column(name: &str, kind: VariableKind, type_name: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.into(),
            kind,
            type_name: type_name.into(),
            required: false,
            automatic: false,
            is_key: false,
            refers_to: None,
        }
    }

    /// A blank project with a page for this source, without any mistake.
    fn made(source: DataSource) -> Project {
        let mut project = templates::blank("Test");
        let name = source.name.clone();
        project.sources.push(source);
        let mut editor = Editor::new(project);
        let edits = page_for(editor.project(), &name).unwrap();
        editor.apply_all("Add a page", edits).unwrap();
        // Twice, so that everything has to find another name.
        let edits = page_for(editor.project(), &name).unwrap();
        editor.apply_all("Add a page", edits).unwrap();
        let project = editor.project().clone();
        let errors: Vec<_> = check(&project)
            .into_iter()
            .filter(|problem| problem.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:#?}");
        crate::document::validate(&project).unwrap();
        project
    }

    fn kinds(page: &Page) -> Vec<(String, String)> {
        let mut found = Vec::new();
        page.root.walk(&mut |node| {
            if let Some(Value::Text(label)) = node.props.get("label") {
                found.push((node.kind.clone(), label.clone()));
            }
        });
        found
    }

    fn has(page: &Page, kind: &str, label: &str) -> bool {
        kinds(page).contains(&(kind.to_string(), label.to_string()))
    }

    #[test]
    fn signing_in_gets_a_page_and_the_others_go_behind_it() {
        use crate::source::{Method, Operation, RestSource};
        let mut project = crate::templates::blank("Shop {1}");
        let mut login = Operation::new("Log in", Purpose::Other, Method::Post, "/login");
        login.body = Value::record([
            ("email", Value::formula("input.email")),
            ("password", Value::formula("input.password")),
        ]);
        project.sources.push(DataSource::new(
            "email",
            SourceKind::Rest(RestSource {
                base_url: "https://shop.example.com".into(),
                operations: vec![login],
                ..RestSource::default()
            }),
        ));
        let mut sign_in = SignIn::new("email", "Log in", "home");
        sign_in.token_path = "token".into();
        project.sign_in = Some(sign_in);
        let edits = page_for_sign_in(&project, &["email".into(), "password".into()]);
        let mut editor = Editor::new(project);
        editor.apply_all("Make a page", edits).unwrap();
        let project = editor.project();
        let found: Vec<_> = check(project)
            .into_iter()
            .map(|problem| problem.message)
            .collect();
        assert!(found.is_empty(), "{found:?}");
        assert_eq!(project.sign_in.as_ref().unwrap().page, "sign-in");
        assert!(project.page("home").unwrap().needs_sign_in);
        let page = project.page("sign-in").unwrap();
        assert!(!page.needs_sign_in);
        assert!(has(page, "text_field", "Password"));
        editor.undo();
        assert_eq!(editor.project().pages.len(), 1);
        assert!(can_sign_out(&crate::templates::admin("A")) && !can_sign_out(editor.project()));
    }

    #[test]
    fn a_table_of_a_database_gets_a_page() {
        let base = DatabaseSource::new(DatabaseEngine::Postgres, "db.example.com", "shop", "app");
        let table = TableInfo {
            schema: "public".into(),
            name: "Order categories".into(),
            is_view: false,
        };
        let columns = [
            ColumnInfo {
                is_key: true,
                automatic: true,
                ..column("id", VariableKind::Number, "bigint")
            },
            ColumnInfo {
                required: true,
                ..column("Full \"name\"", VariableKind::Text, "text")
            },
            column("a.b", VariableKind::Number, "numeric(12,2)"),
            column("day", VariableKind::Date, "date"),
            column("changed_at", VariableKind::Date, "timestamp"),
            column("active", VariableKind::YesNo, "boolean"),
            column("extra", VariableKind::Record, "jsonb"),
            ColumnInfo {
                automatic: true,
                ..column("total", VariableKind::Number, "numeric")
            },
        ];
        let source = import::from_table(&base, &table, &columns);
        assert_eq!(source.name, "order_categories");
        assert_eq!(source.key_field, "id");
        let project = made(source.clone());
        let page = project.page("order-categories").unwrap();
        assert!(project.page("order-categories-2").is_some());
        assert!(has(page, "button", "New order category"));
        assert!(has(page, "text_field", "Full \"name\""));
        assert!(has(page, "number_field", "A b"));
        assert!(has(page, "date_picker", "Day"));
        // The time would be lost in a calendar.
        assert!(has(page, "text_field", "Changed at"));
        assert!(has(page, "checkbox", "Active"));
        for gone in ["Id", "Extra", "Total"] {
            assert!(
                !kinds(page).iter().any(|(_, label)| label == gone),
                "{gone}"
            );
        }

        // A view can only be read.
        let view = TableInfo {
            is_view: true,
            ..table
        };
        let project = made(import::from_table(&base, &view, &columns));
        let page = project.page("order-categories").unwrap();
        assert!(!has(page, "button", "Delete") && !has(page, "button", "Edit"));
        assert!(has(page, "button", "Load again"));

        // Without a key a record can be added and nothing else.
        let project = made(import::from_table(
            &base,
            &table_named("log"),
            &columns[1..],
        ));
        let page = project.page("log").unwrap();
        assert!(has(page, "button", "New record") && !has(page, "button", "Edit"));
    }

    fn table_named(name: &str) -> TableInfo {
        TableInfo {
            schema: String::new(),
            name: name.into(),
            is_view: false,
        }
    }

    #[test]
    fn every_source_of_the_templates_gets_a_page() {
        for template in templates::TEMPLATES {
            let project = template.project("Test");
            for source in &project.sources {
                let Ok(edits) = page_for(&project, &source.name) else {
                    // Only the one for signing in has no list.
                    assert_eq!(source.name, "account");
                    continue;
                };
                let mut editor = Editor::new(project.clone());
                editor.apply_all("Add a page", edits).unwrap();
                let errors = |project: &Project| {
                    check(project)
                        .iter()
                        .filter(|problem| problem.severity == Severity::Error)
                        .count()
                };
                assert_eq!(
                    errors(editor.project()),
                    errors(&project),
                    "{}",
                    source.name
                );
            }
        }
        assert!(page_for(&templates::blank("Test"), "nothing").is_err());
    }
}
