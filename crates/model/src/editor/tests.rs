use super::*;
use crate::action::Tone;
use crate::catalog::{component, Accepts};
use crate::document::{Align, VariableKind};
use crate::templates;
use crate::testing::Dice;

const HOME: &str = "home";
const ROOT: &str = "home-root";

fn sample(kind: &str) -> Node {
    component(kind).unwrap().sample()
}

fn insert_edit(kind: &str, parent: &str, index: usize) -> Edit {
    Edit::InsertNode {
        page: HOME.into(),
        parent: parent.into(),
        index,
        node: sample(kind),
    }
}

fn add(editor: &mut Editor, kind: &str, parent: &str) -> NodeId {
    editor
        .apply(insert_edit(kind, parent, usize::MAX))
        .unwrap()
        .node
        .unwrap()
}

fn set(node: &str, key: &str, value: impl Into<Value>) -> Edit {
    Edit::SetProp {
        page: HOME.into(),
        node: node.into(),
        key: key.into(),
        value: value.into(),
    }
}

fn blank() -> Editor {
    Editor::with_seed(Project::new("Test"), 1)
}

fn children(editor: &Editor, id: &str) -> Vec<NodeId> {
    let node = editor.project().pages[0].root.find(id).unwrap();
    node.children.iter().map(|child| child.id.clone()).collect()
}

#[test]
fn inserting_gives_free_ids_and_names() {
    let mut editor = blank();
    let first = add(&mut editor, "tabs", ROOT);
    let second = add(&mut editor, "tabs", ROOT);
    assert_ne!(first, second);
    let root = &editor.project().pages[0].root;
    assert_eq!(root.find(&first).unwrap().name, "tabs");
    assert_eq!(root.find(&second).unwrap().name, "tabs_2");
    assert_eq!(root.find(&second).unwrap().children[0].name, "tab_3");
    assert_eq!(validate(editor.project()), Ok(()));
}

#[test]
fn a_copy_refers_to_itself() {
    let mut editor = blank();
    let card = add(&mut editor, "card", ROOT);
    let field = add(&mut editor, "text_field", &card);
    let button = add(&mut editor, "button", &card);
    editor
        .apply(Edit::SetEvent {
            page: HOME.into(),
            node: button.clone(),
            event: "click".into(),
            actions: vec![
                Step::ValidateForm {
                    form: Some(card.clone()),
                }
                .into(),
                Step::ShowMessage {
                    text: "Hi {text_field.value}".into(),
                    tone: Tone::Info,
                }
                .into(),
            ],
        })
        .unwrap();
    editor
        .apply(Edit::SetEnabledWhen {
            page: HOME.into(),
            node: button,
            when: Some(Formula::new("LEN(text_field.value) > 1")),
        })
        .unwrap();
    let copy = editor
        .apply(Edit::DuplicateNode {
            page: HOME.into(),
            node: card.clone(),
        })
        .unwrap()
        .node
        .unwrap();
    assert_eq!(children(&editor, ROOT), [card, copy.clone()]);
    let copy = editor.project().pages[0].root.find(&copy).unwrap();
    let names: Vec<&str> = copy.children.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["text_2", "text_field_2", "button_2"]);
    assert_ne!(copy.children[1].id, field);
    let button = &copy.children[2];
    let actions = &button.events["click"];
    assert_eq!(actions[0].step.node(), Some(&copy.id));
    assert_eq!(
        actions[1].step.values(),
        [&Value::text("Hi {text_field_2.value}")]
    );
    assert_eq!(
        button.enabled_when.as_ref().unwrap().source(),
        "LEN(text_field_2.value) > 1"
    );
}

#[test]
fn moving_counts_places_before_the_move() {
    let mut editor = blank();
    let ids: Vec<NodeId> = (0..4).map(|_| add(&mut editor, "text", ROOT)).collect();
    let mut go = |node: &NodeId, index: usize| {
        editor
            .apply(Edit::MoveNode {
                page: HOME.into(),
                node: node.clone(),
                parent: ROOT.into(),
                index,
            })
            .unwrap();
        children(&editor, ROOT)
            .iter()
            .map(|id| ids.iter().position(|other| other == id).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(go(&ids[0], 2), [1, 0, 2, 3]);
    assert_eq!(go(&ids[3], 0), [3, 1, 0, 2]);
    assert_eq!(go(&ids[3], 99), [1, 0, 2, 3]);
    // In front of and behind itself is where it is.
    assert_eq!(go(&ids[0], 1), [1, 0, 2, 3]);
    assert_eq!(go(&ids[0], 2), [1, 0, 2, 3]);
}

#[test]
fn refused_edits_change_nothing() {
    let mut editor = blank();
    let column = add(&mut editor, "column", ROOT);
    let inner = add(&mut editor, "column", &column);
    let button = add(&mut editor, "button", ROOT);
    let split = add(&mut editor, "split", ROOT);
    let tabs = add(&mut editor, "tabs", ROOT);
    let before = editor.project().clone();
    let revision = editor.revision();
    let page = || HOME.to_string();
    let move_to = |node: &str, parent: &str| Edit::MoveNode {
        page: page(),
        node: node.into(),
        parent: parent.into(),
        index: 0,
    };
    let refused = vec![
        move_to(&column, &inner),
        move_to(&column, &column),
        move_to(&column, &button),
        move_to(&column, &tabs),
        move_to(ROOT, &column),
        move_to("nobody", &column),
        move_to(&column, "nobody"),
        move_to(&button, &split),
        insert_edit("dialog", &column, 0),
        insert_edit("page", ROOT, 0),
        insert_edit("text", &tabs, 0),
        insert_edit("text", "nobody", 0),
        Edit::RemoveNode {
            page: page(),
            node: ROOT.into(),
        },
        Edit::DuplicateNode {
            page: page(),
            node: ROOT.into(),
        },
        Edit::WrapNode {
            page: page(),
            node: button.clone(),
            kind: "tabs".into(),
        },
        Edit::WrapNode {
            page: page(),
            node: ROOT.into(),
            kind: "card".into(),
        },
        Edit::UnwrapNode {
            page: page(),
            node: tabs.clone(),
        },
        Edit::RemovePage { page: page() },
        Edit::RemovePage {
            page: "other".into(),
        },
        Edit::AddPage {
            page: Page::new("../evil", "Evil"),
            index: None,
        },
        set(&button, "colour", "red"),
        set(&button, "variant", "purple"),
        set(&button, "label", 3),
        set(&split, "fraction", 7),
        Edit::SetEvent {
            page: page(),
            node: button.clone(),
            event: "explode".into(),
            actions: vec![],
        },
        Edit::SetLayout {
            page: page(),
            node: button.clone(),
            layout: Layout {
                width: Size::Fixed(f64::NAN),
                ..Layout::default()
            },
        },
        Edit::RenameNode {
            page: page(),
            node: button.clone(),
            name: "column".into(),
        },
        Edit::RenameNode {
            page: page(),
            node: button.clone(),
            name: "user".into(),
        },
        Edit::RenameNode {
            page: page(),
            node: button.clone(),
            name: "!".into(),
        },
        Edit::RenameVariable {
            from: "a".into(),
            to: "b".into(),
        },
        Edit::SetVariables {
            variables: vec![Variable {
                initial: Value::Number(f64::INFINITY),
                ..Variable::new("a", VariableKind::Number)
            }],
        },
        Edit::UpdateProject {
            settings: Box::new(ProjectSettings {
                start_page: "nowhere".into(),
                ..ProjectSettings::of(&before)
            }),
        },
    ];
    for edit in refused {
        let text = format!("{edit:?}");
        let error = editor.apply(edit).expect_err(&text);
        assert!(!error.to_string().is_empty());
        assert_eq!(editor.project(), &before, "{text}");
        assert_eq!(editor.revision(), revision);
    }
}

#[test]
fn nesting_has_a_limit() {
    let mut editor = blank();
    let mut parent = ROOT.to_string();
    let mut levels = 1;
    loop {
        match editor.apply(Edit::InsertNode {
            page: HOME.into(),
            parent: parent.clone(),
            index: 0,
            node: Node::new("column"),
        }) {
            Ok(done) => parent = done.node.unwrap(),
            Err(error) => {
                assert!(matches!(error, EditError::NotAllowed(_)));
                break;
            }
        }
        levels += 1;
        assert!(levels < 100);
    }
    assert_eq!(levels, crate::document::MAX_NODE_DEPTH);
}

/// One edit of every kind on the admin template, each one changing something.
fn one_of_each() -> Vec<Edit> {
    let project = templates::admin("Admin");
    let page = || "customers".to_string();
    let node = |name: &str| format!("customers-{name}");
    let mut sources = project.sources.clone();
    sources[0].key_field = "key".into();
    let mut settings = ProjectSettings::of(&project);
    settings.navigation = Navigation::Tabs;
    let mut page_settings = PageSettings::of(project.page("team").unwrap());
    page_settings.roles.push("boss".into());
    vec![
        Edit::InsertNode {
            page: page(),
            parent: node("header"),
            index: 1,
            node: sample("grid"),
        },
        Edit::RemoveNode {
            page: page(),
            node: node("customer_dialog"),
        },
        Edit::MoveNode {
            page: page(),
            node: node("edit_button"),
            parent: node("header"),
            index: 0,
        },
        Edit::DuplicateNode {
            page: page(),
            node: node("customer_dialog"),
        },
        Edit::SetProp {
            page: page(),
            node: node("edit_button"),
            key: "label".into(),
            value: "Change".into(),
        },
        Edit::ClearProp {
            page: page(),
            node: node("customer_table"),
            key: "columns".into(),
        },
        Edit::SetLayout {
            page: page(),
            node: node("edit_button"),
            layout: Layout {
                align: Align::End,
                ..Layout::default()
            },
        },
        Edit::SetEvent {
            page: page(),
            node: node("edit_button"),
            event: "click".into(),
            actions: vec![],
        },
        Edit::SetVisibleWhen {
            page: page(),
            node: node("delete_button"),
            when: None,
        },
        Edit::SetEnabledWhen {
            page: page(),
            node: node("new_button"),
            when: Some(Formula::new("customers.count < 10")),
        },
        Edit::RenameNode {
            page: page(),
            node: node("search"),
            name: "Find me".into(),
        },
        Edit::WrapNode {
            page: page(),
            node: node("customer_table"),
            kind: "card".into(),
        },
        Edit::UnwrapNode {
            page: page(),
            node: node("header"),
        },
        Edit::AddPage {
            page: Page::new("", "Our Orders"),
            index: Some(1),
        },
        Edit::RemovePage {
            page: "overview".into(),
        },
        Edit::MovePage {
            page: "team".into(),
            index: 0,
        },
        Edit::DuplicatePage { page: page() },
        Edit::UpdatePage {
            page: "team".into(),
            settings: page_settings,
        },
        Edit::UpdateProject {
            settings: Box::new(settings),
        },
        Edit::SetVariables {
            variables: vec![Variable::new("tax", VariableKind::Number)],
        },
        Edit::SetSources { sources },
        Edit::RenameVariable {
            from: "tax".into(),
            to: "vat".into(),
        },
        Edit::RenameSource {
            from: "customers".into(),
            to: "clients".into(),
        },
    ]
}

#[test]
fn every_kind_of_edit_can_be_undone_exactly() {
    let mut project = templates::admin("Admin");
    let mut tax = Variable::new("tax", VariableKind::Number);
    tax.remember = true;
    project.variables.push(tax);
    let kinds: HashSet<_> = one_of_each().iter().map(std::mem::discriminant).collect();
    assert_eq!(kinds.len(), 23, "one edit of every kind");
    for edit in one_of_each() {
        let text = format!("{edit:?}");
        let mut editor = Editor::with_seed(project.clone(), 5);
        let outcome = editor.apply(edit).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert!(outcome.changed, "{text}");
        let after = editor.project().clone();
        assert_ne!(after, project, "{text}");
        assert_eq!(validate(&after), Ok(()), "{text}");
        assert!(editor.is_dirty() && editor.can_undo());
        assert!(editor.undo());
        assert_eq!(editor.project(), &project, "{text}");
        assert!(!editor.is_dirty() && !editor.can_undo());
        assert!(editor.redo());
        assert_eq!(editor.project(), &after, "{text}");
        assert!(!editor.redo());
    }
}

#[test]
fn renaming_a_component_keeps_formulas_working() {
    let mut editor = Editor::with_seed(templates::admin("Admin"), 5);
    let done = editor
        .apply(Edit::RenameNode {
            page: "customers".into(),
            node: "customers-search".into(),
            name: "Find me".into(),
        })
        .unwrap();
    assert_eq!(done.node.as_deref(), Some("customers-search"));
    let page = editor.project().page("customers").unwrap();
    assert_eq!(page.root.find("customers-search").unwrap().name, "find_me");
    assert_eq!(
        page.root.find("customers-customer_table").unwrap().props["search"],
        Value::formula("find_me.value")
    );
}

#[test]
fn renaming_data_keeps_everything_working() {
    let mut editor = Editor::with_seed(templates::admin("Admin"), 5);
    editor
        .apply(Edit::RenameSource {
            from: "customers".into(),
            to: "Our Clients".into(),
        })
        .unwrap();
    editor
        .apply(Edit::RenameSource {
            from: "account".into(),
            to: "login".into(),
        })
        .unwrap();
    let project = editor.project();
    assert!(project.source("our_clients").is_some());
    assert_eq!(project.sign_in.as_ref().unwrap().source, "login");
    let problems: Vec<_> = crate::check(project)
        .into_iter()
        .filter(|p| p.severity == crate::Severity::Error)
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");

    let mut editor = Editor::with_seed(templates::dashboard("D"), 5);
    editor
        .apply(Edit::RenameVariable {
            from: "region".into(),
            to: "area".into(),
        })
        .unwrap();
    let page = &editor.project().pages[0];
    let filter = page.root.find("home-region_filter").unwrap();
    assert_eq!(filter.prop("save_to"), "area".into());
    assert_eq!(filter.prop("value"), Value::formula("area"));
    assert_eq!(
        page.root.find("home-order_table").unwrap().prop("filter"),
        Value::formula("OR(area = \"All\", item.region = area)"),
        "the field of the row keeps its name"
    );
}

#[test]
fn typing_in_one_field_is_one_step() {
    let mut editor = blank();
    let button = add(&mut editor, "button", ROOT);
    let start = editor.project().clone();
    for text in ["ButtonS", "ButtonSa", "ButtonSav", "ButtonSave"] {
        editor.apply(set(&button, "label", text)).unwrap();
    }
    assert!(editor.undo());
    assert_eq!(editor.project(), &start);
    editor.redo();
    let node = |editor: &Editor| {
        editor.project().pages[0]
            .root
            .find(&button)
            .unwrap()
            .clone()
    };
    assert_eq!(node(&editor).prop("label"), "ButtonSave".into());

    // After redo, after leaving the field and after saving a new step starts.
    let steps = |editor: &Editor| editor.past.len();
    let before = steps(&editor);
    editor.apply(set(&button, "label", "ButtonSaved")).unwrap();
    assert_eq!(steps(&editor), before + 1);
    editor.finish_typing();
    editor.apply(set(&button, "label", "ButtonSaved!")).unwrap();
    assert_eq!(steps(&editor), before + 2);
    editor.mark_saved();
    editor
        .apply(set(&button, "label", "ButtonSaved!!"))
        .unwrap();
    assert_eq!(steps(&editor), before + 3);
    assert!(editor.is_dirty());
    editor.undo();
    assert!(!editor.is_dirty(), "back at what was saved");
}

#[test]
fn choices_and_other_fields_are_steps_of_their_own() {
    let mut editor = blank();
    let button = add(&mut editor, "button", ROOT);
    let before = editor.past.len();
    for (key, value) in [
        ("variant", "secondary"),
        ("variant", "ghost"),
        ("label", "Butto"),
        ("size", "lg"),
        ("label", "Butt"),
    ] {
        editor.apply(set(&button, key, value)).unwrap();
    }
    assert_eq!(editor.past.len(), before + 5);
}

#[test]
fn dragging_a_corner_is_one_step() {
    let mut editor = blank();
    let image = add(&mut editor, "image", ROOT);
    let before = editor.past.len();
    let start = editor.project().clone();
    for step in 1..20 {
        let layout = Layout {
            width: Size::Fixed(240.0 + f64::from(step)),
            height: Size::Fixed(160.0 + f64::from(step) / 2.0),
            ..Layout::default()
        };
        editor
            .apply(Edit::SetLayout {
                page: HOME.into(),
                node: image.clone(),
                layout,
            })
            .unwrap();
    }
    assert_eq!(editor.past.len(), before + 1);
    editor.undo();
    assert_eq!(editor.project(), &start);

    // From a size that was not a number, and first in one direction only.
    let card = add(&mut editor, "card", ROOT);
    let start = editor.project().clone();
    let before = editor.past.len();
    let padding = start.node(&card).unwrap().1.layout.padding;
    for (width, height) in [
        (100, 0),
        (101, 0),
        (101, 51),
        (101, 52),
        (103, 52),
        (104, 55),
    ] {
        let layout = Layout {
            width: Size::Fixed(f64::from(width)),
            height: match height {
                0 => Size::Hug,
                height => Size::Fixed(f64::from(height)),
            },
            gap: 3.0,
            padding,
            ..Layout::default()
        };
        editor
            .apply(Edit::SetLayout {
                page: HOME.into(),
                node: card.clone(),
                layout,
            })
            .unwrap();
    }
    assert_eq!(editor.past.len(), before + 1);
    editor.undo();
    assert_eq!(editor.project(), &start);
}

#[test]
fn typing_back_to_the_start_leaves_no_step() {
    let mut editor = blank();
    let button = add(&mut editor, "button", ROOT);
    editor.apply(set(&button, "label", "Go")).unwrap();
    editor.mark_saved();
    let steps = editor.past.len();
    for text in ["Goa", "Goal", "Goa"] {
        editor.apply(set(&button, "label", text)).unwrap();
    }
    assert!(editor.is_dirty());
    assert!(editor.apply(set(&button, "label", "Go")).unwrap().changed);
    assert_eq!(editor.past.len(), steps);
    assert!(!editor.is_dirty(), "it is what was saved");
    editor.apply(set(&button, "label", "Gone")).unwrap();
    assert_eq!(editor.past.len(), steps + 1);
    editor.undo();
    assert!(!editor.is_dirty());
    editor.mark_unsaved();
    assert!(editor.is_dirty(), "a restored project has to be saved");
    editor.mark_saved();
    assert!(!editor.is_dirty());
}

#[test]
fn a_name_or_id_that_is_there_twice_means_the_first() {
    let mut editor = blank();
    let part = |kind: &str, id: &str, name: &str| {
        let mut node = Node::new(kind);
        node.id = id.into();
        node.name = name.into();
        node
    };
    let mut button = part("button", "go", "go");
    button.enabled_when = Some(Formula::new("LEN(field.value) > 0"));
    let clear = Step::ClearForm {
        form: Some("field".into()),
    };
    button.events.insert("click".into(), vec![clear.into()]);
    let mut card = part("card", "card", "card");
    card.children = vec![
        part("text_field", "field", "field"),
        part("text_field", "field", "field"),
        button,
    ];
    let paste = |editor: &mut Editor| {
        let done = editor.apply(Edit::InsertNode {
            page: HOME.into(),
            parent: ROOT.into(),
            index: 0,
            node: card.clone(),
        });
        let id = done.unwrap().node.unwrap();
        editor.project().node(&id).unwrap().1.clone()
    };
    for _ in 0..2 {
        let card = paste(&mut editor);
        let (first, button) = (&card.children[0], &card.children[2]);
        assert_ne!(first.id, card.children[1].id);
        assert_eq!(
            button.enabled_when,
            Some(Formula::new(format!("LEN({}.value) > 0", first.name)))
        );
        assert_eq!(button.events["click"][0].step.node(), Some(&first.id));
    }
    assert_eq!(validate(editor.project()), Ok(()));
}

#[test]
fn the_actions_of_an_added_page_follow_new_names() {
    let mut editor = blank();
    editor
        .apply(Edit::SetVariables {
            variables: vec![Variable::new("search", VariableKind::Text)],
        })
        .unwrap();
    let mut page = Page::new("other", "Other");
    let mut field = sample("text_field");
    field.name = "search".into();
    page.root.children.push(field);
    page.on_open = vec![Step::ShowMessage {
        text: "{search.value}".into(),
        tone: Tone::Info,
    }
    .into()];
    editor.apply(Edit::AddPage { page, index: None }).unwrap();
    let page = &editor.project().pages[1];
    assert_eq!(page.root.children[0].name, "search_2");
    assert_eq!(
        page.on_open[0].step.values(),
        [&Value::text("{search_2.value}")]
    );
}

#[test]
fn a_secret_does_not_get_into_the_project() {
    use crate::source::{Header, HeaderValue, RestSource, SourceKind};
    let mut editor = Editor::with_seed(templates::admin("Admin"), 1);
    let before = editor.project().clone();
    let with = |value: HeaderValue| {
        let mut sources = before.sources.clone();
        let SourceKind::Rest(RestSource { headers, .. }) = &mut sources[0].kind else {
            unreachable!()
        };
        headers.push(Header::new("Authorization", value));
        Edit::SetSources { sources }
    };
    let error = editor
        .apply(with(HeaderValue::text("Bearer hunter2")))
        .unwrap_err();
    assert!(error.to_string().contains("Turn it into a secret"));
    assert!(!error.to_string().contains("hunter2"));
    assert_eq!(editor.project(), &before);
    editor
        .apply(with(HeaderValue::secret("api key", "Bearer ")))
        .unwrap();

    let mut variable = Variable::new("password", VariableKind::Text);
    let variables = vec![variable.clone()];
    editor.apply(Edit::SetVariables { variables }).unwrap();
    variable.initial = "hunter2".into();
    let variables = vec![variable];
    let error = editor.apply(Edit::SetVariables { variables }).unwrap_err();
    assert!(!error.to_string().contains("hunter2"));

    // A file that has one already can still be edited.
    let mut project = before.clone();
    if let SourceKind::Rest(rest) = &mut project.sources[0].kind {
        let secret = HeaderValue::text("Bearer hunter2");
        rest.headers.push(Header::new("Authorization", secret));
    }
    let mut sources = project.sources.clone();
    sources[1].key_field = "number".into();
    let mut editor = Editor::with_seed(project, 1);
    editor.apply(Edit::SetSources { sources }).unwrap();
}

#[test]
fn typing_inside_actions_variables_and_settings_joins_too() {
    let mut editor = blank();
    let button = add(&mut editor, "button", ROOT);
    let before = editor.past.len();
    for text in ["H", "He", "Hel"] {
        editor
            .apply(Edit::SetEvent {
                page: HOME.into(),
                node: button.clone(),
                event: "click".into(),
                actions: vec![Step::ShowMessage {
                    text: text.into(),
                    tone: Tone::Info,
                }
                .into()],
            })
            .unwrap();
    }
    // The first one adds the action, the others type in it.
    assert_eq!(editor.past.len(), before + 2);
    for name in ["Tes", "Test 2", "Test 23"] {
        let mut settings = ProjectSettings::of(editor.project());
        settings.name = name.into();
        editor
            .apply(Edit::UpdateProject {
                settings: Box::new(settings),
            })
            .unwrap();
    }
    assert_eq!(editor.past.len(), before + 3);
    assert_eq!(editor.undo_label(), Some("Change the application"));
}

#[test]
fn edits_without_effect_are_not_steps() {
    let mut editor = blank();
    let button = add(&mut editor, "button", ROOT);
    editor.apply(set(&button, "label", "Go")).unwrap();
    editor.undo();
    let revision = editor.revision();
    let outcome = editor.apply(set(&button, "label", "Button")).unwrap();
    assert!(!outcome.changed);
    assert!(editor.can_redo(), "redo is still possible");
    assert_eq!(editor.revision(), revision);
}

#[test]
fn several_edits_are_one_step_or_none() {
    let mut editor = blank();
    let start = editor.project().clone();
    let bad = [
        insert_edit("text", ROOT, 0),
        insert_edit("text", "nobody", 0),
    ];
    assert!(editor.apply_all("Paste", bad).is_err());
    assert_eq!(editor.project(), &start);
    assert!(!editor.can_undo() && !editor.is_dirty());
    let good = [insert_edit("text", ROOT, 0), insert_edit("button", ROOT, 0)];
    assert!(editor.apply_all("Paste", good).unwrap().changed);
    assert_eq!(editor.undo_label(), Some("Paste"));
    assert_eq!(children(&editor, ROOT).len(), 2);
    editor.undo();
    assert_eq!(editor.project(), &start);
}

#[test]
fn pages() {
    let mut editor = blank();
    let page = || Page::new("", "Home");
    let add = |editor: &mut Editor, index| {
        editor
            .apply(Edit::AddPage {
                page: page(),
                index,
            })
            .unwrap()
            .page
            .unwrap()
    };
    assert_eq!(add(&mut editor, None), "home-2");
    assert_eq!(add(&mut editor, Some(0)), "home-3");
    let order = |editor: &Editor| -> Vec<PageId> {
        editor
            .project()
            .pages
            .iter()
            .map(|p| p.id.clone())
            .collect()
    };
    assert_eq!(order(&editor), ["home-3", "home", "home-2"]);
    editor
        .apply(Edit::MovePage {
            page: "home-3".into(),
            index: 3,
        })
        .unwrap();
    assert_eq!(order(&editor), ["home", "home-2", "home-3"]);
    let next = editor
        .apply(Edit::RemovePage { page: HOME.into() })
        .unwrap();
    assert_eq!(next.page.as_deref(), Some("home-2"));
    assert_eq!(editor.project().start_page, "home-2");
}

#[test]
fn history_has_a_limit() {
    let mut editor = blank();
    for _ in 0..MAX_HISTORY + 20 {
        editor.apply(insert_edit("spacer", ROOT, 0)).unwrap();
    }
    let mut count = 0;
    while editor.undo() {
        count += 1;
    }
    assert_eq!(count, MAX_HISTORY);
    assert_eq!(children(&editor, ROOT).len(), 20);
    assert!(editor.is_dirty(), "the saved state is out of reach");
}

/// Any component of any page.
fn any_node(dice: &mut Dice, project: &Project) -> (PageId, Node) {
    let page = &project.pages[dice.roll(project.pages.len())];
    let mut nodes = Vec::new();
    page.root.walk(&mut |node| nodes.push(node));
    (page.id.clone(), nodes[dice.roll(nodes.len())].clone())
}

fn any_value(dice: &mut Dice) -> Value {
    match dice.roll(8) {
        0 => Value::Empty,
        1 => Value::text(["a", "primary", "customers", "é {user.name}", "#ff0000"][dice.roll(5)]),
        2 => (dice.roll(200) as i32 - 50).into(),
        3 => (dice.roll(2) == 0).into(),
        4 => Value::formula(["customers.count", "1 +", "search.value"][dice.roll(3)]),
        5 => Value::from(vec!["One", "Two"]),
        6 => Value::List(vec![Value::record([("field", "name")])]),
        _ => Value::Number(f64::NAN),
    }
}

fn any_actions(dice: &mut Dice) -> Vec<Action> {
    let choices = Step::choices();
    (0..dice.roll(4))
        .map(|_| Action::new(choices[dice.roll(choices.len())].1.clone()))
        .collect()
}

fn any_edit(dice: &mut Dice, project: &Project) -> Edit {
    let (page, node) = any_node(dice, project);
    let (_, other) = any_node(dice, project);
    let catalog = catalog::catalog();
    let spec = &catalog[dice.roll(catalog.len())];
    let names = ["a", "Name", "customers", "user", "x y", "search", ""];
    let index = dice.roll(6);
    let id = node.id.clone();
    let when = match dice.roll(3) {
        0 => None,
        1 => Some(Formula::new("customers.count > 1")),
        _ => Some(Formula::new("half (typed")),
    };
    match dice.roll(26) {
        0..=3 => Edit::InsertNode {
            page,
            parent: id,
            index,
            node: spec.sample(),
        },
        4 => Edit::InsertNode {
            page,
            parent: id,
            index,
            node: other,
        },
        5 | 6 => Edit::RemoveNode { page, node: id },
        7 | 8 => {
            // Mostly within the same page, so that many moves are possible.
            let own = project.page(&page).unwrap();
            let mut nodes = Vec::new();
            own.root.walk(&mut |node| nodes.push(node.id.clone()));
            Edit::MoveNode {
                page,
                node: id,
                parent: nodes[dice.roll(nodes.len())].clone(),
                index,
            }
        }
        9 => Edit::DuplicateNode { page, node: id },
        10 | 11 => {
            let props = component(&node.kind).map_or(&[][..], |spec| spec.props);
            let key = match props.len() {
                0 => "none",
                count => props[dice.roll(count)].key,
            };
            Edit::SetProp {
                page,
                node: id,
                key: key.into(),
                value: any_value(dice),
            }
        }
        12 => Edit::ClearProp {
            page,
            node: id,
            key: "label".into(),
        },
        13 => Edit::SetLayout {
            page,
            node: id,
            layout: Layout {
                width: [Size::Hug, Size::Fill, Size::Fixed(dice.roll(500) as f64)][dice.roll(3)],
                gap: dice.roll(6) as f64 - 1.0,
                ..Layout::default()
            },
        },
        14 => {
            let events = component(&node.kind).map_or(&[][..], |spec| spec.events);
            let event = match events.len() {
                0 => "none",
                count => events[dice.roll(count)].key,
            };
            Edit::SetEvent {
                page,
                node: id,
                event: event.into(),
                actions: any_actions(dice),
            }
        }
        15 => Edit::SetVisibleWhen {
            page,
            node: id,
            when,
        },
        16 => Edit::SetEnabledWhen {
            page,
            node: id,
            when,
        },
        17 => Edit::RenameNode {
            page,
            node: id,
            name: names[dice.roll(names.len())].into(),
        },
        18 => Edit::WrapNode {
            page,
            node: id,
            kind: spec.kind.into(),
        },
        19 => Edit::UnwrapNode { page, node: id },
        20 => match dice.roll(4) {
            0 => Edit::AddPage {
                page: Page::new("", names[dice.roll(names.len())]),
                index: Some(index),
            },
            1 => Edit::DuplicatePage { page },
            _ => Edit::RemovePage { page },
        },
        21 => Edit::MovePage { page, index },
        22 => {
            let mut settings = PageSettings::of(project.page(&page).unwrap());
            settings.name.push('x');
            settings.on_open = any_actions(dice);
            Edit::UpdatePage { page, settings }
        }
        23 => {
            let mut settings = ProjectSettings::of(project);
            settings.start_page = page;
            settings.window.width = any_value(dice).as_number().unwrap_or(5.0);
            Edit::UpdateProject {
                settings: Box::new(settings),
            }
        }
        24 => {
            let mut variables = project.variables.clone();
            let mut variable = Variable::new(names[dice.roll(names.len())], VariableKind::Text);
            variable.initial = any_value(dice);
            variables.push(variable);
            if dice.roll(3) == 0 {
                variables.clear();
            }
            Edit::SetVariables { variables }
        }
        _ => match (project.sources.first(), project.variables.first()) {
            (Some(source), _) if dice.roll(2) == 0 => Edit::RenameSource {
                from: source.name.clone(),
                to: format!("s{index}"),
            },
            (_, Some(variable)) => Edit::RenameVariable {
                from: variable.name.clone(),
                to: format!("v{index}"),
            },
            _ => Edit::SetSources {
                sources: project.sources.iter().rev().cloned().collect(),
            },
        },
    }
}

#[test]
fn random_edits_keep_the_document_valid_and_undoable() {
    let mut accepted = HashSet::new();
    let mut refused = 0;
    for seed in 1..=12 {
        let mut dice = Dice(seed * 7919);
        let start = if seed % 2 == 0 {
            templates::admin("Admin")
        } else {
            templates::form("Form")
        };
        let mut editor = Editor::with_seed(start.clone(), seed);
        // The project after every step, to compare with undo and redo.
        let mut states = vec![start];
        for _ in 0..250 {
            let edit = any_edit(&mut dice, editor.project());
            let kind = std::mem::discriminant(&edit);
            let text = format!("{edit:?}");
            let steps = editor.past.len();
            match editor.apply(edit) {
                Ok(outcome) => {
                    if let Some(id) = &outcome.node {
                        assert!(editor.project().node(id).is_some(), "{text}");
                    }
                    if outcome.changed {
                        accepted.insert(kind);
                        if editor.past.len() < steps {
                            // Typed back to where the step began.
                            states.pop();
                            assert_eq!(Some(editor.project()), states.last(), "{text}");
                        } else {
                            if editor.past.len() == steps && steps < MAX_HISTORY {
                                states.pop();
                            }
                            states.push(editor.project().clone());
                        }
                    } else {
                        assert_eq!(Some(editor.project()), states.last(), "{text}");
                    }
                }
                Err(_) => {
                    refused += 1;
                    assert_eq!(Some(editor.project()), states.last(), "{text}");
                }
            }
            assert_eq!(validate(editor.project()), Ok(()), "{text}");
            if dice.roll(40) == 0 {
                editor.finish_typing();
            }
        }
        // Checking a strange but valid document must not panic either, and it
        // must still open after saving.
        crate::check(editor.project());
        let files = crate::store::to_files(editor.project()).unwrap();
        assert_eq!(&crate::store::from_files(&files).unwrap(), editor.project());

        let steps = editor.past.len();
        for back in 1..=steps {
            assert!(editor.undo());
            assert_eq!(editor.project(), &states[states.len() - 1 - back]);
        }
        for forward in 1..=steps {
            assert!(editor.redo());
            assert_eq!(
                editor.project(),
                &states[states.len() - 1 - steps + forward]
            );
        }
    }
    assert!(
        accepted.len() >= 22,
        "only {} kinds were tried",
        accepted.len()
    );
    assert!(refused > 100, "only {refused} were refused");
}

#[test]
fn everything_in_the_palette_can_be_dropped_somewhere() {
    for spec in catalog::catalog().iter().filter(|spec| !spec.hidden) {
        let mut editor = blank();
        let parent = if spec.parents == Some(&["tabs"]) {
            add(&mut editor, "tabs", ROOT)
        } else {
            ROOT.into()
        };
        let id = add(&mut editor, spec.kind, &parent);
        assert!(editor.project().node(&id).is_some());
        if spec.accepts == Accepts::Any && spec.max_children.is_none() {
            add(&mut editor, "text", &id);
        }
        let errors: Vec<_> = crate::check(editor.project())
            .into_iter()
            .filter(|p| p.severity == crate::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{}: {errors:#?}", spec.kind);
    }
}

#[test]
fn what_points_at_something_removed_is_reported_and_comes_back() {
    let errors = |editor: &Editor| -> Vec<String> {
        crate::check(editor.project())
            .into_iter()
            .filter(|problem| problem.severity == crate::Severity::Error)
            .map(|problem| problem.message)
            .collect()
    };
    let removals = [
        (
            Edit::RemovePage {
                page: "overview".into(),
            },
            "The page “overview” does not exist.",
        ),
        (
            Edit::RemovePage {
                page: "sign-in".into(),
            },
            "The page for signing in does not exist.",
        ),
        (
            Edit::RemoveNode {
                page: "customers".into(),
                node: "customers-customer_dialog".into(),
            },
            "“Open a dialog” uses a component that is not on this page.",
        ),
        (
            Edit::RemoveNode {
                page: "customers".into(),
                node: "customers-search".into(),
            },
            "There is nothing called “search”.",
        ),
        (
            Edit::SetSources { sources: vec![] },
            "There is no data source called “customers”.",
        ),
    ];
    for (edit, message) in removals {
        let mut editor = Editor::with_seed(templates::admin("Admin"), 5);
        assert_eq!(errors(&editor), [""; 0]);
        editor.apply(edit).unwrap();
        let found = errors(&editor);
        assert!(
            found.iter().any(|text| text.starts_with(message)),
            "{message}: {found:#?}"
        );
        editor.undo();
        assert_eq!(errors(&editor), [""; 0]);
    }
}

#[test]
fn cutting_and_pasting_on_another_page_keeps_what_belongs_together() {
    let mut editor = Editor::with_seed(templates::admin("Admin"), 5);
    let start = editor.project().clone();
    let dialog = "customers-customer_dialog";
    let node = start.node(dialog).unwrap().1.clone();
    let cut = Edit::RemoveNode {
        page: "customers".into(),
        node: dialog.into(),
    };
    let paste = Edit::InsertNode {
        page: "team".into(),
        parent: "team-root".into(),
        index: 0,
        node: node.clone(),
    };
    editor.apply_all("Move", [cut, paste.clone()]).unwrap();
    assert_eq!(editor.project().node(dialog).unwrap().0.id, "team");
    assert_eq!(editor.project().node(dialog).unwrap().1, &node);
    assert!(editor.undo());
    assert_eq!(editor.project(), &start);

    // A copy gets ids of its own, and no action in it points at the original.
    let copy = editor.apply(paste).unwrap().node.unwrap();
    let copy = editor.project().node(&copy).unwrap().1;
    let mut inside = HashSet::new();
    copy.walk(&mut |node| {
        inside.insert(node.id.clone());
    });
    copy.walk(&mut |node| {
        assert!(start.node(&node.id).is_none());
        for action in node.events.values().flatten() {
            action.walk(&mut |action| {
                if let Some(id) = action.step.node() {
                    assert!(inside.contains(id), "{id} is on another page");
                }
            });
        }
    });
}

#[test]
fn fields_of_a_later_version_survive_opening_editing_and_saving() {
    use crate::store::{from_files, to_files};
    let mut project = templates::admin("Admin");
    project
        .variables
        .push(Variable::new("tax", VariableKind::Number));
    let mut files = to_files(&project).unwrap();
    let mut mark = |file: &str, places: &[&str]| {
        let mut json: Json = serde_json::from_slice(&files[file]).unwrap();
        for place in places {
            let part = json.pointer_mut(place).unwrap_or_else(|| panic!("{place}"));
            part["later"] = serde_json::json!({ "at": place });
        }
        files.insert(file.into(), serde_json::to_vec(&json).unwrap());
    };
    let head = [
        "",
        "/theme",
        "/window",
        "/sign_in",
        "/variables/0",
        "/sources/0",
        "/sources/0/kind/rest",
        "/sources/0/kind/rest/operations/0",
        "/sources/1/fields/0",
        "/sources/1/kind/table",
        "/sources/2/kind/sample",
    ];
    // The form of the sign-in page: its actions are in the last component.
    let page = [
        "",
        "/root",
        "/root/layout",
        "/root/children/0",
        "/root/children/0/children/4/events/click/1",
        "/root/children/0/children/4/events/click/1/on_error/0",
    ];
    mark("project.json", &head);
    mark("pages/sign-in.json", &page);

    let mut editor = Editor::with_seed(from_files(&files).unwrap(), 3);
    let mut settings = ProjectSettings::of(editor.project());
    settings.name = "Other".into();
    let mut page_settings = PageSettings::of(editor.project().page("sign-in").unwrap());
    page_settings.name = "Hello".into();
    for edit in [
        Edit::UpdateProject {
            settings: Box::new(settings),
        },
        Edit::UpdatePage {
            page: "sign-in".into(),
            settings: page_settings,
        },
        Edit::RenameSource {
            from: "account".into(),
            to: "service".into(),
        },
        Edit::RenameVariable {
            from: "tax".into(),
            to: "vat".into(),
        },
        Edit::RenameNode {
            page: "sign-in".into(),
            node: "sign-in-email".into(),
            name: "address".into(),
        },
    ] {
        assert!(editor.apply(edit).unwrap().changed);
    }
    let files = to_files(editor.project()).unwrap();
    for (file, places) in [
        ("project.json", &head[..]),
        ("pages/sign-in.json", &page[..]),
    ] {
        let json: Json = serde_json::from_slice(&files[file]).unwrap();
        for place in places {
            assert_eq!(
                json.pointer(&format!("{place}/later/at")),
                Some(&Json::from(*place)),
                "{file}{place}"
            );
        }
    }
}
