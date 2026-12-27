//! The properties and the layout of what is selected.
//!
//! The fields are made from the catalog, so a new property of a component
//! appears here by itself. With several components selected the properties they
//! share are shown, and a change goes to all of them.

use std::rc::Rc;

use silka::core::input::{KeyCode, NamedKey};
use silka::core::view::{pad, tagged};
use silka::paint::{Color, Insets};
use silka::prelude::*;
use silka::widgets::menu::{item, separator, MenuEntry};
use silka::widgets::text_field::ArrowKeys;
use silka::widgets::ToastTone;
use studio_model::catalog::{
    self, Column, ColumnAlign, Editor, PropGroup, PropSpec, Series, FORMATS,
};
use studio_model::document::{Align, Edges, Justify, Layout, Node, NodeId, Project, Size};
use studio_model::editor::Edit;
use studio_model::names::{names_at, NameKind, NamePlace};
use studio_model::store;
use studio_model::style;
use studio_model::{DataSource, Field, Formula, Value, VariableKind};

use crate::area::area;
use crate::canvas::columns_of;
use crate::files::Pick;
use crate::formula_field::{formula_field, FormulaInput, FormulaKind, FormulaPlace};
use crate::icons::{kind_icon, named as named_icon};
use crate::kit::*;
use crate::languages::translation_of;
use crate::studio::{RightTab, Studio};

const MIXED: &str = "Different values";

/// The same with whether it is typed, or chosen at once.
type ApplyField = Rc<dyn Fn(&str, bool) -> Result<(), String>>;

/// The colours that make sense as the colour of a component; the ones for
/// under the pointer and while pressed follow by themselves.
fn offered_colors() -> impl Iterator<Item = &'static style::ColorName> {
    style::COLORS.iter().filter(|c| {
        !["hover", "pressed", "ring", "selection", "disabled"]
            .iter()
            .any(|word| c.token.contains(word))
    })
}

fn swatch_color(studio: &Studio, value: &str) -> Option<Color> {
    let dark = active_theme().appearance == Appearance::Dark;
    let preset = studio.peek(|p| p.theme.preset).unwrap_or_default();
    style::resolve_color(value, preset, dark).map(Color::hexa)
}

// ---------------------------------------------------------------------------
// Changing the selected components
// ---------------------------------------------------------------------------

impl Studio {
    pub(crate) fn selected_nodes(&self) -> Vec<Node> {
        let selection = self.selection.get();
        self.read_page(|_, page| {
            selection
                .iter()
                .filter_map(|id| page.root.find(id).cloned())
                .collect()
        })
        .unwrap_or_default()
    }

    /// Gives a property of all selected components a value, or with `None` the
    /// value it has by itself.
    pub fn set_prop(&self, key: &str, value: Option<Value>, typing: bool) -> Result<(), String> {
        let page = self.page.peek();
        let edits = self
            .selection
            .peek()
            .into_iter()
            .map(|node| match &value {
                Some(value) => Edit::SetProp {
                    page: page.clone(),
                    node,
                    key: key.to_string(),
                    value: value.clone(),
                },
                None => Edit::ClearProp {
                    page: page.clone(),
                    node,
                    key: key.to_string(),
                },
            })
            .collect();
        if !typing {
            self.finish_typing();
        }
        let done = self.edit_typing(&format!("prop:{key}"), "Change components", edits);
        if !typing {
            self.finish_typing();
        }
        done
    }

    /// The same, for a choice that is made at once: what goes wrong is a
    /// message, because there is no field to show it at.
    fn choose_prop(&self, key: &str, value: Option<Value>) {
        if let Err(error) = self.set_prop(key, value, false) {
            self.say(ToastTone::Warning, error);
        }
    }

    /// Uses other data. What was chosen from the fields of the old data means
    /// nothing for the new, so the fields that fit best are chosen again.
    fn choose_source(&self, key: &str, name: &str) {
        let edits = self.peek_page(|project, own| {
            let source = project.source(name);
            let page = self.page.peek();
            let mut edits = Vec::new();
            for node in &self.selection.peek() {
                let mut set = |key: &str, value: Value| {
                    edits.push(Edit::SetProp {
                        page: page.clone(),
                        node: node.clone(),
                        key: key.into(),
                        value,
                    });
                };
                set(key, Value::text(name));
                if let (Some(source), Some(node)) = (source, own.root.find(node)) {
                    for (key, value) in fitting_fields(source, node) {
                        set(key, value);
                    }
                }
            }
            edits
        });
        self.edit_all("Use other data", edits.unwrap_or_default());
    }

    pub fn change_layout(
        &self,
        what: &str,
        typing: bool,
        change: impl Fn(&mut Layout),
    ) -> Result<(), String> {
        let page = self.page.peek();
        let selection = self.selection.peek();
        let edits = self.peek_page(|_, own| {
            selection
                .iter()
                .filter_map(|id| own.root.find(id))
                .map(|node| {
                    let mut layout = node.layout.clone();
                    change(&mut layout);
                    Edit::SetLayout {
                        page: page.clone(),
                        node: node.id.clone(),
                        layout,
                    }
                })
                .collect()
        });
        if !typing {
            self.finish_typing();
        }
        let done = self.edit_typing(
            &format!("layout:{what}"),
            "Change the layout",
            edits.unwrap_or_default(),
        );
        if !typing {
            self.finish_typing();
        }
        done
    }

    fn set_layout(&self, change: impl Fn(&mut Layout)) {
        if let Err(error) = self.change_layout("", false, change) {
            self.say(ToastTone::Warning, error);
        }
    }

    fn set_when(&self, visible: bool, when: Option<Formula>) -> Result<(), String> {
        let page = self.page.peek();
        let edits = self
            .selection
            .peek()
            .into_iter()
            .map(|node| {
                let (page, when) = (page.clone(), when.clone());
                if visible {
                    Edit::SetVisibleWhen { page, node, when }
                } else {
                    Edit::SetEnabledWhen { page, node, when }
                }
            })
            .collect();
        let field = if visible { "visible" } else { "enabled" };
        self.edit_typing(field, "Change a condition", edits)
    }
}

/// The value all of them have, or `None` when they differ.
fn shared<T: PartialEq>(nodes: &[Node], of: impl Fn(&Node) -> T) -> Option<T> {
    let mut values = nodes.iter().map(of);
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

/// The properties all of them have.
fn shared_props(nodes: &[Node]) -> Vec<&'static PropSpec> {
    let spec = |node: &Node| catalog::component(&node.kind);
    let Some(first) = nodes.first().and_then(spec) else {
        return Vec::new();
    };
    first
        .props
        .iter()
        .filter(|prop| {
            nodes[1..].iter().all(|node| {
                spec(node)
                    .and_then(|s| s.prop(prop.key))
                    .is_some_and(|other| other.editor == prop.editor && other.title == prop.title)
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------

pub fn inspector(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let nodes = studio.selected_nodes();
    let tab = studio.right_tab.get();
    if nodes.is_empty() {
        return stretched([
            panel_title("Properties", []),
            nothing(
                "Nothing selected",
                "Click something on the page to change it. Click an empty place to change the page \
                 itself.",
            ),
        ]);
    }
    let turn = studio.clone();
    let tabs = choices(
        "Right side",
        &[
            (RightTab::Properties, "Properties"),
            (RightTab::Layout, "Layout"),
            (RightTab::Actions, "Actions"),
        ],
        tab,
        move |tab| {
            turn.right_tab.set_if_changed(tab);
        },
    );
    let sections = match tab {
        RightTab::Properties => property_sections(&studio, &nodes),
        RightTab::Layout => layout_sections(&studio, &nodes),
        RightTab::Actions => vec![component("actions", crate::actions::actions)],
    };
    // One key per selection: the fields of another component must not take
    // over the cursor and the undo steps of these.
    let key = nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>();
    stretched([
        header(&studio, &nodes),
        pad(edges(0.0, EDGE, 8.0, EDGE), tabs).into(),
        divider().color_raw(line_color(&active_theme())).into(),
        expanded(
            scroll_view(tagged("first field", stretched(sections)))
                .key(format!("{tab:?} {}", key.join(" ")))
                .focusable(false),
        )
        .into(),
        component("help", help),
    ])
}

fn header(studio: &Studio, nodes: &[Node]) -> View {
    let node = &nodes[nodes.len() - 1];
    let spec = catalog::component(&node.kind);
    let title = spec.map_or(node.kind.as_str(), |s| s.title);
    if nodes.len() > 1 {
        return panel_title(&format!("{} components", nodes.len()), []);
    }
    let is_page = studio.peek_page(|_, page| page.root.id == node.id) == Some(true);
    if is_page {
        return panel_title("Page", []);
    }
    let (page, id) = (studio.page.peek(), node.id.clone());
    let (naming, about) = (studio.clone(), studio.clone());
    let name = bound_input(
        studio,
        "name",
        "Name of the component",
        node.name.clone(),
        title,
        move |name| {
            naming.edit_typing(
                "name",
                "Rename",
                vec![Edit::RenameNode {
                    page: page.clone(),
                    node: id.clone(),
                    name: name.to_string(),
                }],
            )
        },
    );
    pad(
        edges(8.0, EDGE, 8.0, EDGE),
        row([
            sized(
                20.0,
                FIELD,
                align_start(kind_icon(&node.kind).color_raw(soft_ink(&active_theme()))),
            ),
            sized(76.0, FIELD, align_start(strong(title))),
            View::from(expanded(
                area("", name)
                    .role(silka::core::access::AccessRole::Container)
                    .focusable(false)
                    .quiet()
                    .on_hover(move |on| {
                        if on {
                            about.help.set_if_changed(Some((
                                "Name".into(),
                                "What formulas and actions call this component. It is not shown \
                                 in the application."
                                    .into(),
                            )));
                        }
                    }),
            )),
        ])
        .spacing(4.0)
        .cross(CrossAlign::Start),
    )
    .into()
}

/// What the property under the pointer is for. It has a place of its own, so
/// that nothing jumps and nothing covers the fields.
fn help(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let (title, words) = studio.help.get().unwrap_or_else(|| {
        (
            "What is what".into(),
            "Point at something to read about it. A blue square means that you changed the \
             property; click it for more."
                .into(),
        )
    });
    stretched([
        divider().color_raw(line_color(&active_theme())).into(),
        high(
            72.0,
            column([
                View::from(strong(title).size(11.0)),
                small(words).max_lines(3).into(),
            ])
            .spacing(2.0)
            .cross(CrossAlign::Stretch)
            .padding(edges(7.0, EDGE, 0.0, EDGE)),
        ),
    ])
}

/// One property: its name, the field, and a mark that shows whether it was
/// changed and opens the choices for it.
fn property_row(
    studio: &Studio,
    title: &str,
    words: &str,
    changed: bool,
    options: Vec<(&'static str, &'static str)>,
    pick: impl Fn(&str) + Clone + 'static,
    control: View,
) -> View {
    let t = active_theme();
    let (help, menu) = (studio.clone(), studio.clone());
    let text = (title.to_string(), words.to_string());
    let dot = if changed {
        t.color.accent
    } else {
        line_color(&t)
    };
    let mark = stack(Vec::<View>::new())
        .background(dot)
        .corners(t.corners(3.5));
    let name = format!("Options for {title}");
    let mark = area(&name, sized(16.0, FIELD, center(sized(7.0, 7.0, mark))))
        .on_down()
        .on_press(move |press| {
            let entries: Vec<MenuEntry> = options
                .iter()
                .map(|(id, title)| item(*id, *title).enabled(!id.is_empty()).into())
                .collect();
            menu.popup_under(press.rect, entries, pick.clone());
        });
    let line = row([View::from(expanded(named(title, control))), mark.into()])
        .spacing(2.0)
        .cross(CrossAlign::Start);
    area("", line)
        .role(silka::core::access::AccessRole::Container)
        .focusable(false)
        .quiet()
        .on_hover(move |on| {
            if on {
                help.help.set_if_changed(Some(text.clone()));
            }
        })
        .into()
}

fn property_sections(studio: &Studio, nodes: &[Node]) -> Vec<View> {
    let props = shared_props(nodes);
    let mut sections = Vec::new();
    for group in [
        PropGroup::Content,
        PropGroup::Data,
        PropGroup::Look,
        PropGroup::Rules,
    ] {
        let rows: Vec<_> = props
            .iter()
            .filter(|p| p.group == group)
            .map(|p| prop_row(studio, nodes, p))
            .collect();
        if !rows.is_empty() {
            sections.push(section(studio, group.title(), rows));
        }
    }
    let is_page = nodes
        .iter()
        .any(|n| catalog::component(&n.kind).is_some_and(|s| s.hidden));
    if is_page {
        sections.extend(page_section(studio));
    } else {
        sections.push(conditions(studio, nodes));
    }
    if props.is_empty() && nodes.len() > 1 {
        sections.insert(
            0,
            nothing(
                "Nothing in common",
                "These components have no properties that are the same. Select fewer of them.",
            ),
        );
    }
    sections
}

fn conditions(studio: &Studio, nodes: &[Node]) -> View {
    let row = |visible: bool| {
        let (title, words) = if visible {
            (
                "Show when",
                "Only shown while this is true. Empty: always. For example: total > 0",
            )
        } else {
            (
                "Enable when",
                "Can only be used while this is true. Empty: always.",
            )
        };
        let when = shared(nodes, |n| {
            if visible {
                n.visible_when.clone()
            } else {
                n.enabled_when.clone()
            }
        });
        let saved = when.clone().flatten().map(|f| f.source().to_string());
        let (apply, reset) = (studio.clone(), studio.clone());
        let control = formula_field(
            studio,
            FormulaInput {
                field: if visible { "visible" } else { "enabled" }.into(),
                label: title.into(),
                saved: saved.clone().unwrap_or_default(),
                placeholder: if when.is_none() { MIXED } else { "Always" }.into(),
                kind: FormulaKind::Formula,
                place: place_of(studio, false),
            },
            Rc::new(move |text| {
                let when = Some(text)
                    .filter(|t| !t.trim().is_empty())
                    .map(Formula::new);
                apply.set_when(visible, when)
            }),
        );
        property_row(
            studio,
            title,
            words,
            saved.is_some(),
            vec![("reset", "Always")],
            move |_| {
                reset.finish_typing();
                drop(reset.set_when(visible, None));
            },
            control,
        )
    };
    section(studio, "Conditions", vec![row(true), row(false)])
}

/// The settings of the page itself, when the page is what is selected.
fn page_section(studio: &Studio) -> Option<View> {
    let page = studio.peek_page(|project, page| {
        (
            page.id.clone(),
            page.in_menu,
            page.icon.clone(),
            project.start_page == page.id,
            page.needs_sign_in,
            page.name.clone(),
        )
    })?;
    let (id, in_menu, icon, is_start, sign_in, name) = page;
    let s = || (studio.clone(), id.clone());
    let row = |title: &str, words: &str, control: View| {
        property_row(
            studio,
            title,
            words,
            false,
            vec![("", "Nothing to choose")],
            |_| {},
            control,
        )
    };
    let ((naming, p1), (menu, p2), (pick, p3), (start, p4), (sign, p5)) = (s(), s(), s(), s(), s());
    let name = bound_input(
        studio,
        "page name",
        "Name of the page",
        name,
        "",
        move |text| {
            if text.trim().is_empty() {
                return Err("Type a name.".into());
            }
            let settings = naming
                .peek(|p| p.page(&p1).map(studio_model::editor::PageSettings::of))
                .flatten();
            let Some(mut settings) = settings else {
                return Ok(());
            };
            settings.name = text.to_string();
            naming.edit_typing(
                "page name",
                "Rename page",
                vec![Edit::UpdatePage {
                    page: p1.clone(),
                    settings,
                }],
            )
        },
    );
    let rows = vec![
        row("Name", "What the page is called in the menu.", name),
        row(
            "Icon",
            "The picture in front of the name in the menu.",
            icon_popup(studio, "Icon", icon.as_deref().unwrap_or(""), move |icon| {
                pick.change_page(&p3, |s| s.icon = icon.map(str::to_string));
            }),
        ),
        row(
            "In the menu",
            "Without this the page can only be opened by a button or a link.",
            small_switch("In the menu", in_menu, move |on| {
                menu.change_page(&p2, |s| s.in_menu = on);
            }),
        ),
        row(
            "Start page",
            "The page the application opens with.",
            small_switch("Start page", is_start, move |on| {
                if on {
                    start.make_start_page(&p4);
                } else {
                    start.say(
                        ToastTone::Info,
                        "Choose another page as the start page instead.",
                    );
                }
            }),
        ),
        row(
            "After sign-in",
            "Only for people who have signed in.",
            small_switch("After sign-in", sign_in, move |on| {
                sign.change_page(&p5, |s| s.needs_sign_in = on);
            }),
        ),
    ];
    Some(section(studio, "Page", rows))
}

// ---------------------------------------------------------------------------
// One field per kind of property
// ---------------------------------------------------------------------------

/// Where a formula of the selected component is.
fn place_of(studio: &Studio, per_row: bool) -> FormulaPlace {
    FormulaPlace {
        page: Some(studio.page.peek()),
        node: studio.selection.peek_with(|s| s.last().cloned()),
        per_row,
        ..FormulaPlace::default()
    }
}

fn prop_row(studio: &Studio, nodes: &[Node], prop: &'static PropSpec) -> View {
    let value = shared(nodes, |n| n.prop(prop.key));
    let changed = nodes
        .iter()
        .any(|n| n.props.get(prop.key).is_some_and(|v| *v != prop.default));
    let is_formula = matches!(value, Some(Value::Formula(_)));
    // A text can be a formula by typing `=`; the others need another field.
    let own_formula = !matches!(
        prop.editor,
        Editor::Text | Editor::LongText | Editor::Formula | Editor::Field | Editor::Variable
    );
    let mut options = vec![if changed {
        ("reset", "Back to the default")
    } else {
        ("", "This is the default")
    }];
    if own_formula {
        options.push(if is_formula {
            ("value", "Use a fixed value")
        } else {
            ("formula", "Work it out with a formula")
        });
    }
    let (choose, literal, key) = (studio.clone(), value.clone(), prop.key);
    let control = match &value {
        Some(Value::Formula(formula)) if own_formula => {
            let apply = studio.clone();
            formula_field(
                studio,
                FormulaInput {
                    field: format!("prop:{key}"),
                    label: prop.title.into(),
                    saved: formula.source().to_string(),
                    placeholder: "For example: price * 2".into(),
                    kind: FormulaKind::Formula,
                    place: place_of(studio, prop.per_row),
                },
                Rc::new(move |text| {
                    apply.set_prop(key, Some(Value::Formula(Formula(text.to_string()))), true)
                }),
            )
        }
        _ => {
            let field = value_field(studio, prop, value.as_ref());
            let is_text = matches!(prop.editor, Editor::Text | Editor::LongText);
            let translation = match nodes {
                [node] if is_text => translation_of(studio, node, prop.key),
                _ => None,
            };
            match translation {
                Some(translation) => column([field, translation])
                    .spacing(4.0)
                    .cross(CrossAlign::Stretch)
                    .into(),
                None => field,
            }
        }
    };
    property_row(
        studio,
        prop.title,
        prop.help,
        changed,
        options,
        move |id| match id {
            "formula" => {
                // Begins with what it was, so the field is not a riddle.
                let text = match &literal {
                    Some(Value::Number(_)) => literal.as_ref().map(Value::to_text),
                    Some(Value::Bool(on)) => Some(on.to_string()),
                    Some(Value::Text(text)) => Some(format!("{text:?}")),
                    _ => None,
                };
                let text = text.unwrap_or_else(|| "0".into());
                choose.choose_prop(key, Some(Value::Formula(Formula(text))));
            }
            _ => choose.choose_prop(key, None),
        },
        control,
    )
}

/// The field for a property. `None` means that the components differ.
fn value_field(studio: &Studio, prop: &'static PropSpec, value: Option<&Value>) -> View {
    let key = prop.key;
    let title = prop.title;
    let field = format!("prop:{key}");
    let mixed = value.is_none();
    let text = value.map(Value::to_typed).unwrap_or_default();
    let hint = if mixed { MIXED } else { "" };
    let s = studio.clone();
    let pick_text = move |chosen: &str| {
        s.choose_prop(key, Some(Value::text(chosen)));
    };
    match prop.editor {
        Editor::Text | Editor::LongText | Editor::Formula => {
            let s = studio.clone();
            let is_formula = prop.editor == Editor::Formula;
            let hint = if is_formula && !mixed {
                "Text or =formula"
            } else {
                hint
            };
            formula_field(
                studio,
                FormulaInput {
                    field,
                    label: title.into(),
                    saved: text,
                    placeholder: hint.into(),
                    kind: if prop.editor == Editor::LongText {
                        FormulaKind::LongText
                    } else {
                        FormulaKind::Text
                    },
                    place: place_of(studio, prop.per_row),
                },
                Rc::new(move |text| {
                    let value = match text.trim().replace(',', ".").parse::<f64>() {
                        // Kept as typed when writing the number would change it.
                        Ok(n) if is_formula && Value::Number(n).to_text() == text => {
                            Value::Number(n)
                        }
                        _ => Value::from_typed(text),
                    };
                    s.set_prop(key, Some(value), true)
                }),
            )
        }
        Editor::Options => {
            let s = studio.clone();
            let lines = value
                .and_then(Value::as_list)
                .map(|items| items.iter().map(Value::to_text).collect::<Vec<_>>())
                .unwrap_or_default()
                .join("\n");
            let hint = if mixed {
                MIXED
            } else {
                "One choice on each line"
            };
            long_input(studio, &field, title, lines, hint, move |text| {
                let items = text
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(Value::text)
                    .collect();
                s.set_prop(key, Some(Value::List(items)), true)
            })
        }
        Editor::Number { min, max, step } => {
            let s = studio.clone();
            number_field_of(
                studio,
                &field,
                title,
                value,
                hint,
                (min, max, step),
                move |n, typing| s.set_prop(key, n.map(Value::Number), typing),
            )
        }
        Editor::Switch => {
            let s = studio.clone();
            let on = value.and_then(Value::as_bool).unwrap_or(false);
            let control = small_switch(title, on, move |on| s.choose_prop(key, Some(on.into())));
            if mixed {
                row([wide(34.0, control), faint(MIXED).into()])
                    .spacing(8.0)
                    .cross(CrossAlign::Center)
                    .into()
            } else {
                control
            }
        }
        Editor::Choice(options) => {
            let shown = options
                .iter()
                .find(|(k, _)| *k == text)
                .map_or(if mixed { MIXED } else { "Choose" }, |(_, title)| title);
            let now = text.clone();
            popup_button(
                studio,
                title,
                body(shown),
                shown,
                move || {
                    options
                        .iter()
                        .map(|(k, title)| item(*k, *title).radio(*k == now).into())
                        .collect()
                },
                pick_text,
            )
            .into()
        }
        Editor::Color => {
            let s = studio.clone();
            color_field(studio, &field, title, &text, mixed, move |color, typing| {
                s.set_prop(key, color.map(Value::text), typing)
            })
        }
        Editor::Icon => {
            let s = studio.clone();
            icon_popup(studio, title, &text, move |icon| {
                s.choose_prop(key, Some(icon.map_or(Value::Empty, Value::text)));
            })
        }
        Editor::Image => {
            let s = studio.clone();
            image_popup(studio, title, &text, mixed, move |path| {
                s.choose_prop(key, Some(path.map_or(Value::Empty, Value::text)));
            })
        }
        Editor::Source => source_popup(studio, prop, value),
        Editor::Field => {
            let s = studio.clone();
            let fields = fields_of_selection(studio);
            let shown = if text.is_empty() { hint } else { &text };
            if fields.is_empty() {
                let hint = if mixed { MIXED } else { "Name of a field" };
                bound_input(studio, &field, title, text, hint, move |text| {
                    s.set_prop(key, Some(Value::text(text)), true)
                })
            } else {
                field_popup(studio, title, shown, fields, pick_text)
            }
        }
        Editor::Variable => {
            let names: Vec<_> = studio
                .peek(|p| p.variables.iter().map(|v| v.name.clone()).collect())
                .unwrap_or_default();
            let shown = match (mixed, text.is_empty()) {
                (true, _) => MIXED,
                (_, true) => "None",
                _ => &text,
            };
            field_popup(studio, title, shown, names, pick_text)
        }
        Editor::Columns => columns_editor(studio, key, value),
        Editor::Series => series_editor(studio, key, value),
    }
}

fn long_input(
    studio: &Studio,
    field: &str,
    label: &str,
    saved: String,
    placeholder: &str,
    apply: impl Fn(&str) -> Result<(), String> + 'static,
) -> View {
    let (shown, error) = studio.draft_of(field, saved);
    let (typing, key) = (studio.clone(), field.to_string());
    let t = active_theme();
    let typed = text_area(shown)
        .key(field)
        .label(label)
        .placeholder(placeholder)
        .rows(4)
        .padding(Insets::symmetric(7.0, 4.0))
        .corners(t.corners(5.0))
        .on_change(move |text| typing.typed(&key, text, || apply(text)));
    with_error(typed.into(), error)
}

/// A number: typed, or changed with the arrows up and down.
fn number_field_of(
    studio: &Studio,
    field: &str,
    label: &str,
    value: Option<&Value>,
    placeholder: &str,
    (min, max, step): (f64, f64, f64),
    apply: impl Fn(Option<f64>, bool) -> Result<(), String> + 'static,
) -> View {
    let saved = value.map(Value::to_text).unwrap_or_default();
    let now = value.and_then(Value::as_number);
    let apply = Rc::new(apply);
    let typed_apply = apply.clone();
    let (shown, error) = studio.draft_of(field, saved);
    let (typing, done, key) = (studio.clone(), studio.clone(), field.to_string());
    let typed = input(shown, label)
        .key(field)
        .placeholder(placeholder)
        .arrow_keys(ArrowKeys::Bubble)
        .on_change(move |text| {
            typing.typed(&key, text, || {
                let clean = text.trim().replace(',', ".");
                if clean.is_empty() {
                    return typed_apply(None, true);
                }
                match clean.parse::<f64>() {
                    Ok(n) if (min..=max).contains(&n) => typed_apply(Some(n), true),
                    Ok(_) if min.is_finite() && max.is_finite() && max < 1e6 => Err(format!(
                        "Type a number from {} to {}.",
                        Value::Number(min).to_text(),
                        Value::Number(max).to_text()
                    )),
                    Ok(_) if min.is_finite() => Err(format!(
                        "Type a number of {} or more.",
                        Value::Number(min).to_text()
                    )),
                    _ => Err("Type a number.".into()),
                }
            });
        })
        .on_submit(move |_| done.finish_typing());
    let steps = studio.clone();
    let typed = area("", typed)
        .role(silka::core::access::AccessRole::Container)
        .focusable(false)
        .quiet()
        .on_key(move |k| {
            let by = match k.code {
                KeyCode::Named(NamedKey::ArrowUp) => step,
                KeyCode::Named(NamedKey::ArrowDown) => -step,
                _ => return false,
            };
            if !k.modifiers.is_empty() {
                return false;
            }
            let from = now.unwrap_or(min.max(0.0));
            let next = ((from + by) / step).round() * step;
            steps.draft.set(None);
            drop(apply(Some(next.clamp(min, max)), true));
            true
        });
    with_error(typed.into(), error)
}

fn swatch(color: Option<Color>) -> View {
    let t = active_theme();
    let filled = stack(Vec::<View>::new())
        .background(color.unwrap_or(invisible()))
        .border(1.0, pale_ink(&t))
        .corners(t.corners(3.0));
    sized(14.0, 14.0, filled)
}

fn color_field(
    studio: &Studio,
    field: &str,
    label: &str,
    value: &str,
    mixed: bool,
    apply: impl Fn(Option<&str>, bool) -> Result<(), String> + 'static,
) -> View {
    let named = style::color(value);
    let is_own = named.is_none() && !value.is_empty();
    let shown = match (named, mixed) {
        (Some(c), _) => c.title,
        (_, true) => MIXED,
        _ if is_own => "Own color",
        _ => "None",
    };
    let apply = Rc::new(apply);
    let (picked, now, s) = (apply.clone(), value.to_string(), studio.clone());
    let button = popup_button(
        studio,
        label,
        row([swatch(swatch_color(studio, value)), body(shown).into()])
            .spacing(6.0)
            .cross(CrossAlign::Center),
        shown,
        move || {
            let mut entries: Vec<MenuEntry> =
                vec![item("", "None").radio(now.is_empty()).into(), separator()];
            entries.extend(
                offered_colors().map(|c| item(c.token, c.title).radio(c.token == now).into()),
            );
            entries.push(separator());
            entries.push(item("#3366CC", "Own color…").radio(is_own).into());
            entries
        },
        move |chosen| {
            let done = picked(Some(chosen).filter(|c| !c.is_empty()), false);
            if let Err(error) = done {
                s.say(ToastTone::Warning, error);
            }
        },
    );
    if !is_own {
        return button.into();
    }
    let code = bound_input(
        studio,
        field,
        &format!("{label} code"),
        value.to_string(),
        "#RRGGBB",
        move |text| {
            let text = text.trim();
            let full = if text.starts_with('#') {
                text.to_string()
            } else {
                format!("#{text}")
            };
            if style::parse_hex(&full).is_none() {
                return Err("Type six digits or letters from A to F, such as #3366CC.".into());
            }
            apply(Some(&full), true)
        },
    );
    column([View::from(button), code])
        .spacing(4.0)
        .cross(CrossAlign::Stretch)
        .into()
}

fn icon_title(name: &str) -> String {
    let words = name.replace('.', " ");
    let mut letters = words.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

pub fn icon_popup(
    studio: &Studio,
    label: &str,
    value: &str,
    pick: impl Fn(Option<&str>) + 'static,
) -> View {
    let shown = if value.is_empty() {
        "None".to_string()
    } else {
        icon_title(value)
    };
    let picture = named_icon(value).map(|icon| View::from(small_icon(icon)));
    let (now, pick) = (value.to_string(), Rc::new(pick));
    popup_button(
        studio,
        label,
        row(picture.into_iter().chain([body(&shown).into()]))
            .spacing(6.0)
            .cross(CrossAlign::Center),
        &shown,
        move || {
            std::iter::once(item("", "None").radio(now.is_empty()).into())
                .chain(
                    style::ICONS
                        .iter()
                        .map(|name| item(*name, icon_title(name)).radio(*name == now).into()),
                )
                .collect()
        },
        move |chosen| pick(Some(chosen).filter(|c| !c.is_empty())),
    )
    .into()
}

pub fn image_popup(
    studio: &Studio,
    label: &str,
    value: &str,
    mixed: bool,
    pick: impl Fn(Option<&str>) + 'static,
) -> View {
    let shown = match (mixed, value.rsplit('/').next()) {
        (true, _) => MIXED,
        (_, Some(name)) if !name.is_empty() => name,
        _ => "None",
    };
    let (listing, choosing) = (studio.clone(), studio.clone());
    let (now, pick) = (value.to_string(), Rc::new(pick));
    popup_button(
        studio,
        label,
        body(shown),
        shown,
        move || {
            let folder = listing.folder.peek().unwrap_or_default();
            let assets = store::list_assets(&folder).unwrap_or_default();
            let mut entries: Vec<MenuEntry> = vec![item("", "None").radio(now.is_empty()).into()];
            entries.extend(assets.iter().map(|path| {
                let name = path.rsplit('/').next().unwrap_or(path);
                item(path.as_str(), name).radio(*path == now).into()
            }));
            entries.push(separator());
            entries.push(item("choose", "Choose a picture…").into());
            entries
        },
        move |chosen| {
            if chosen != "choose" {
                pick(Some(chosen).filter(|c| !c.is_empty()));
                return;
            }
            let (studio, pick) = (choosing.clone(), pick.clone());
            let start = choosing.default_place();
            choosing.ask(Pick::Image, "Choose a picture", start, move |file| {
                let Some(folder) = studio.folder.peek() else {
                    return;
                };
                match store::import_asset(&folder, &file) {
                    Ok(path) => pick(Some(&path)),
                    Err(error) => studio.say(ToastTone::Error, error.to_string()),
                }
            });
        },
    )
    .into()
}

/// What a table or a chart shows of data it did not have before. Nothing when
/// what is chosen exists in the new data as well.
fn fitting_fields(source: &DataSource, node: &Node) -> Vec<(&'static str, Value)> {
    let known = source.known_fields();
    let has = |name: &str| known.iter().any(|field| field == name);
    let mut found = Vec::new();
    match node.kind.as_str() {
        "table" => {
            let columns = Column::list_from(&node.prop("columns"));
            let fits = columns.iter().any(|column| has(&column.field));
            if !fits && !known.is_empty() {
                found.push(("columns", Column::list_to(&columns_of(source))));
            }
        }
        "bar_chart" | "line_chart" | "pie_chart" => {
            let is_link = |name: &str| name == source.key_field || name.ends_with("_id");
            let kinds = |kinds: &[VariableKind]| -> Vec<&Field> {
                let of_kind = |f: &&Field| kinds.contains(&f.kind) && !is_link(&f.name);
                source.fields.iter().filter(of_kind).collect()
            };
            let title = |field: &Field| match field.title.is_empty() {
                true => field.name.clone(),
                false => field.title.clone(),
            };
            let words = [VariableKind::Text, VariableKind::YesNo];
            let days = [VariableKind::Date];
            let names = match node.kind.as_str() {
                "line_chart" => [kinds(&days), kinds(&words)].concat(),
                _ => [kinds(&words), kinds(&days)].concat(),
            };
            if !has(&node.prop("category").to_text()) {
                if let Some(field) = names.first() {
                    found.push(("category", Value::text(&field.name)));
                    // The same name often stands in many rows.
                    found.push(("add_up", true.into()));
                }
            }
            let numbers = kinds(&[VariableKind::Number]);
            let first = numbers.first();
            if node.kind == "pie_chart" {
                if let Some(field) = first.filter(|_| !has(&node.prop("value").to_text())) {
                    found.push(("value", Value::text(&field.name)));
                }
            } else {
                let series = Series::list_from(&node.prop("series"));
                if let Some(field) = first.filter(|_| !series.iter().any(|s| has(&s.field))) {
                    let one = Series::new(&field.name, title(field));
                    found.push(("series", Series::list_to(&[one])));
                }
            }
        }
        _ => {}
    }
    found
}

fn source_popup(studio: &Studio, prop: &'static PropSpec, value: Option<&Value>) -> View {
    let names: Vec<_> = studio
        .peek(|p| p.sources.iter().map(|s| s.name.clone()).collect())
        .unwrap_or_default();
    let shown = match value {
        None => MIXED.to_string(),
        Some(Value::Text(name)) if !name.is_empty() => name.clone(),
        Some(Value::List(rows)) if !rows.is_empty() => format!("{} example rows", rows.len()),
        Some(_) => "None".into(),
    };
    let now = value
        .and_then(Value::as_text)
        .unwrap_or_default()
        .to_string();
    let (s, key) = (studio.clone(), prop.key);
    popup_button(
        studio,
        prop.title,
        body(&shown),
        &shown,
        move || {
            let mut entries: Vec<MenuEntry> = names
                .iter()
                .map(|name| {
                    item(name.as_str(), name.as_str())
                        .radio(*name == now)
                        .into()
                })
                .collect();
            if entries.is_empty() {
                entries.push(
                    item("", "There is no data in this project yet")
                        .enabled(false)
                        .into(),
                );
            }
            entries
        },
        move |chosen| s.choose_source(key, chosen),
    )
    .into()
}

fn field_popup(
    studio: &Studio,
    label: &str,
    shown: &str,
    names: Vec<String>,
    pick: impl Fn(&str) + Clone + 'static,
) -> View {
    let now = shown.to_string();
    popup_button(
        studio,
        label,
        body(shown),
        shown,
        move || {
            std::iter::once(item("", "None").into())
                .chain(
                    names
                        .iter()
                        .map(|n| item(n.as_str(), n.as_str()).radio(*n == now).into()),
                )
                .collect()
        },
        pick,
    )
    .into()
}

/// The names of the fields in the rows the selected component shows.
fn fields_of_selection(studio: &Studio) -> Vec<String> {
    let (page, id): (_, Option<NodeId>) = (
        studio.page.peek(),
        studio.selection.peek_with(|s| s.last().cloned()),
    );
    studio
        .peek(|project: &Project| {
            let node = id.as_ref().and_then(|id| project.node(id))?.1;
            match node.prop("source") {
                Value::List(rows) => {
                    let mut names = Vec::new();
                    for name in rows
                        .iter()
                        .filter_map(Value::as_record)
                        .flat_map(|r| r.keys())
                    {
                        if !names.contains(name) {
                            names.push(name.clone());
                        }
                    }
                    Some(names)
                }
                _ => {
                    let place = NamePlace {
                        page: Some(&page),
                        node: id.as_ref(),
                        per_row: true,
                        in_action: false,
                        in_request: false,
                    };
                    let item = names_at(project, place)
                        .into_iter()
                        .find(|n| n.kind == NameKind::Item)?;
                    Some(item.fields.into_iter().map(|f| f.name).collect())
                }
            }
        })
        .flatten()
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Lists of columns and series
// ---------------------------------------------------------------------------

/// One entry of a list with its buttons, and its fields when it is open.
fn list_entry(
    studio: &Studio,
    list: &str,
    index: usize,
    title: &str,
    remove: impl Fn() + 'static,
    up: Option<Rc<dyn Fn()>>,
    fields: impl FnOnce() -> Vec<View>,
) -> View {
    let t = active_theme();
    let id = format!("{list} {index}");
    // Closed by default, so the set holds the open ones.
    let open = studio.folded.with(|f| f.contains(&id));
    let toggle = studio.clone();
    let shown = if title.is_empty() {
        "Without a name"
    } else {
        title
    };
    let head = area(
        shown,
        high(
            FIELD,
            row([
                small_icon(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size_raw(10.0)
                .color_raw(soft_ink(&active_theme()))
                .into(),
                View::from(expanded(body(shown))),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center)
            .padding(Insets::symmetric(6.0, 0.0)),
        ),
    )
    .expanded(open)
    .on_press(move |_| {
        toggle.folded.update(|f| {
            if !f.remove(&id) {
                f.insert(id.clone());
            }
        });
    });
    let mut tools = vec![View::from(expanded(head))];
    if let Some(up) = up {
        tools.push(
            icon_tool(
                small_icon(IconName::ChevronUp).size_raw(12.0),
                &format!("Move {shown} up"),
                true,
            )
            .on_press(move |_| up())
            .into(),
        );
    }
    tools.push(
        icon_tool(
            small_icon(IconName::Minus).size_raw(12.0),
            &format!("Remove {shown}"),
            true,
        )
        .on_press(move |_| remove())
        .into(),
    );
    let mut parts = vec![line(FIELD, 0.0, tools)];
    if open {
        parts.push(
            column(fields())
                .spacing(4.0)
                .cross(CrossAlign::Stretch)
                .padding(edges(2.0, 6.0, 8.0, 6.0))
                .into(),
        );
    }
    column(parts)
        .cross(CrossAlign::Stretch)
        .border(1.0, line_color(&t))
        .corners(t.corners(5.0))
        .into()
}

/// A shorter name column than in the main list, since these are inside it.
fn inner(name: &str, control: View) -> View {
    column([View::from(small(name)), control])
        .spacing(2.0)
        .cross(CrossAlign::Stretch)
        .into()
}

fn list_of(entries: Vec<View>, add: &str, on_add: impl Fn() + 'static) -> View {
    let add = area(
        add,
        high(
            FIELD,
            row([
                small_icon(IconName::Plus)
                    .size_raw(12.0)
                    .color(ColorToken::Accent)
                    .into(),
                View::from(body(add).text_color(ColorToken::Accent)),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center)
            .padding(Insets::symmetric(6.0, 0.0)),
        ),
    )
    .on_press(move |_| on_add());
    column(entries.into_iter().chain([add.into()]))
        .spacing(4.0)
        .cross(CrossAlign::Stretch)
        .into()
}

/// The field for the name of a field: chosen from the data when that is known.
fn field_choice(studio: &Studio, field: &str, label: &str, value: &str, apply: ApplyField) -> View {
    let names = fields_of_selection(studio);
    if names.is_empty() {
        return bound_input(studio, field, label, value.to_string(), "", move |text| {
            apply(text, true)
        });
    }
    let shown = if value.is_empty() { "None" } else { value };
    field_popup(studio, label, shown, names, move |name| {
        drop(apply(name, false));
    })
}

fn columns_editor(studio: &Studio, key: &'static str, value: Option<&Value>) -> View {
    let Some(value) = value else {
        return align_start(faint(MIXED));
    };
    let columns = Rc::new(Column::list_from(value));
    // Changes column `i` of the list as it is now, not as it was drawn.
    let change = |i: usize| {
        let (studio, columns) = (studio.clone(), columns.clone());
        Rc::new(move |typing: bool, f: &dyn Fn(&mut Column)| {
            let mut list = (*columns).clone();
            if let Some(column) = list.get_mut(i) {
                f(column);
            }
            studio.set_prop(key, Some(Column::list_to(&list)), typing)
        })
    };
    let replace = {
        let studio = studio.clone();
        Rc::new(move |list: Vec<Column>| studio.choose_prop(key, Some(Column::list_to(&list))))
    };
    let entries = columns.iter().enumerate().map(|(i, c)| {
        let without = {
            let (columns, replace) = (columns.clone(), replace.clone());
            move || {
                let mut list = (*columns).clone();
                list.remove(i);
                replace(list);
            }
        };
        let up = (i > 0).then(|| {
            let (columns, replace) = (columns.clone(), replace.clone());
            Rc::new(move || {
                let mut list = (*columns).clone();
                list.swap(i, i - 1);
                replace(list);
            }) as Rc<dyn Fn()>
        });
        let title = if c.title.is_empty() {
            &c.field
        } else {
            &c.title
        };
        list_entry(studio, key, i, title, without, up, || {
            let id = |part: &str| format!("{key}:{i}:{part}");
            let (a, b, d, e, f, g) = (
                change(i),
                change(i),
                change(i),
                change(i),
                change(i),
                change(i),
            );
            let format = FORMATS
                .iter()
                .find(|(k, _)| *k == c.format)
                .map_or("As it is", |(_, title)| title);
            let now = c.format.clone();
            vec![
                inner(
                    "Title",
                    bound_input(
                        studio,
                        &id("title"),
                        "Column title",
                        c.title.clone(),
                        "",
                        move |t| a(true, &|c| c.title = t.to_string()),
                    ),
                ),
                inner(
                    "Field",
                    field_choice(
                        studio,
                        &id("field"),
                        "Column field",
                        &c.field,
                        Rc::new(move |t, typing| b(typing, &|c| c.field = t.to_string())),
                    ),
                ),
                inner(
                    "Shown as",
                    popup_button(
                        studio,
                        "Column format",
                        body(format),
                        format,
                        move || {
                            std::iter::once(item("", "As it is").radio(now.is_empty()).into())
                                .chain(
                                    FORMATS
                                        .iter()
                                        .map(|(k, title)| item(*k, *title).radio(*k == now).into()),
                                )
                                .collect()
                        },
                        move |k| drop(d(false, &|c| c.format = k.to_string())),
                    )
                    .into(),
                ),
                inner(
                    "Placed",
                    choices(
                        "Column alignment",
                        &[
                            (ColumnAlign::Start, "Left"),
                            (ColumnAlign::Center, "Center"),
                            (ColumnAlign::End, "Right"),
                        ],
                        c.align,
                        move |align| drop(e(false, &|c| c.align = align)),
                    ),
                ),
                inner(
                    "Width",
                    number_field_of(
                        studio,
                        &id("width"),
                        "Column width",
                        Some(&c.width.map_or(Value::Empty, Value::Number)),
                        "Automatic",
                        (20.0, 2000.0, 10.0),
                        move |n, typing| f(typing, &|c| c.width = n),
                    ),
                ),
                line(
                    FIELD,
                    8.0,
                    [
                        wide(
                            34.0,
                            small_switch("Show as a badge", c.badge, move |on| {
                                drop(g(false, &|c| c.badge = on));
                            }),
                        ),
                        faint("Show as a badge").into(),
                    ],
                ),
            ]
        })
    });
    let entries: Vec<_> = entries.collect();
    let (add, list, s) = (replace.clone(), columns.clone(), studio.clone());
    list_of(entries, "Add a column", move || {
        let mut list = (*list).clone();
        let free = fields_of_selection(&s)
            .into_iter()
            .find(|name| !list.iter().any(|c| c.field == *name));
        let name = free.unwrap_or_else(|| "field".into());
        list.push(Column::new(
            name.clone(),
            icon_title(&name.replace('_', ".")),
        ));
        s.folded.update(|f| {
            f.insert(format!("{key} {}", list.len() - 1));
        });
        add(list);
    })
}

fn series_editor(studio: &Studio, key: &'static str, value: Option<&Value>) -> View {
    let Some(value) = value else {
        return align_start(faint(MIXED));
    };
    let series = Rc::new(Series::list_from(value));
    let change = |i: usize| {
        let (studio, series) = (studio.clone(), series.clone());
        Rc::new(move |typing: bool, f: &dyn Fn(&mut Series)| {
            let mut list = (*series).clone();
            if let Some(one) = list.get_mut(i) {
                f(one);
            }
            studio.set_prop(key, Some(Series::list_to(&list)), typing)
        })
    };
    let replace = {
        let studio = studio.clone();
        Rc::new(move |list: Vec<Series>| studio.choose_prop(key, Some(Series::list_to(&list))))
    };
    let entries = series.iter().enumerate().map(|(i, one)| {
        let (list, put) = (series.clone(), replace.clone());
        let without = move || {
            let mut list = (*list).clone();
            list.remove(i);
            put(list);
        };
        let title = if one.title.is_empty() {
            &one.field
        } else {
            &one.title
        };
        list_entry(studio, key, i, title, without, None, || {
            let id = |part: &str| format!("{key}:{i}:{part}");
            let (a, b, c) = (change(i), change(i), change(i));
            vec![
                inner(
                    "Title",
                    bound_input(
                        studio,
                        &id("title"),
                        "Series title",
                        one.title.clone(),
                        "",
                        move |t| a(true, &|s| s.title = t.to_string()),
                    ),
                ),
                inner(
                    "Field with the numbers",
                    field_choice(
                        studio,
                        &id("field"),
                        "Series field",
                        &one.field,
                        Rc::new(move |t, typing| b(typing, &|s| s.field = t.to_string())),
                    ),
                ),
                inner(
                    "Color",
                    color_field(
                        studio,
                        &id("color"),
                        "Series color",
                        one.color.as_deref().unwrap_or(""),
                        false,
                        move |color, typing| c(typing, &|s| s.color = color.map(str::to_string)),
                    ),
                ),
            ]
        })
    });
    let entries: Vec<_> = entries.collect();
    let (list, s) = (series.clone(), studio.clone());
    list_of(entries, "Add a series", move || {
        let mut list = (*list).clone();
        let free = fields_of_selection(&s)
            .into_iter()
            .find(|name| !list.iter().any(|x| x.field == *name));
        let name = free.unwrap_or_else(|| "field".into());
        list.push(Series::new(
            name.clone(),
            icon_title(&name.replace('_', ".")),
        ));
        s.folded.update(|f| {
            f.insert(format!("{key} {}", list.len() - 1));
        });
        replace(list);
    })
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// Which of the three ways of measuring, without the number.
#[derive(Clone, Copy, PartialEq)]
enum Fit {
    Hug,
    Fill,
    Fixed,
}

fn fit(size: Size) -> Fit {
    match size {
        Size::Hug => Fit::Hug,
        Size::Fill => Fit::Fill,
        Size::Fixed(_) => Fit::Fixed,
    }
}

fn step_text(steps: f64) -> String {
    format!("{} pt", Value::Number(steps * style::STEP_POINTS).to_text())
}

/// A distance, chosen from the steps of the theme.
fn space_popup(
    studio: &Studio,
    label: &str,
    value: Option<f64>,
    pick: impl Fn(f64) + 'static,
) -> View {
    let shown = value.map_or(MIXED.to_string(), step_text);
    let pick = Rc::new(pick);
    popup_button(
        studio,
        label,
        body(&shown),
        &shown,
        move || {
            style::SPACE_STEPS
                .iter()
                .map(|s| {
                    item(s.to_string(), step_text(*s))
                        .radio(value == Some(*s))
                        .into()
                })
                .collect()
        },
        move |chosen| {
            if let Ok(steps) = chosen.parse() {
                pick(steps);
            }
        },
    )
    .into()
}

fn layout_sections(studio: &Studio, nodes: &[Node]) -> Vec<View> {
    let row = |title: &'static str,
               words: &str,
               is_default: &dyn Fn(&Layout) -> bool,
               reset: fn(&mut Layout),
               control: View| {
        let changed = nodes.iter().any(|n| !is_default(&n.layout));
        let s = studio.clone();
        let option = if changed {
            ("reset", "Back to the default")
        } else {
            ("", "This is the default")
        };
        property_row(
            studio,
            title,
            words,
            changed,
            vec![option],
            move |_| s.set_layout(reset),
            control,
        )
    };

    let size = |across: bool| {
        let get = move |l: &Layout| if across { l.width } else { l.height };
        let put = move |l: &mut Layout, size: Size| {
            if across {
                l.width = size;
            } else {
                l.height = size;
            }
        };
        let label = if across { "Width" } else { "Height" };
        let value = shared(nodes, |n| get(&n.layout));
        let (s, measured, id) = (
            studio.clone(),
            studio.surface.clone(),
            nodes[nodes.len() - 1].id.clone(),
        );
        let pick = choices(
            label,
            &[
                (Fit::Hug, "Content"),
                (Fit::Fill, "Fill"),
                (Fit::Fixed, "Fixed"),
            ],
            value.map_or(Fit::Hug, fit),
            move |fit| {
                // Fixed begins with the size it has now, so nothing jumps.
                let zoom = s.zoom.peek();
                let now = measured.rect(&id).map_or(120.0, |r| {
                    let points = if across { r.size.width } else { r.size.height };
                    f64::from((points / zoom).round())
                });
                s.set_layout(move |l| {
                    let size = match fit {
                        Fit::Hug => Size::Hug,
                        Fit::Fill => Size::Fill,
                        Fit::Fixed => match get(l) {
                            Size::Fixed(points) => Size::Fixed(points),
                            _ => Size::Fixed(now),
                        },
                    };
                    put(l, size);
                });
            },
        );
        let Some(Size::Fixed(points)) = value else {
            return pick;
        };
        let s = studio.clone();
        let what = if across { "width" } else { "height" };
        let number = number_field_of(
            studio,
            &format!("layout:{what}"),
            &format!("{label} in points"),
            Some(&Value::Number(points)),
            "",
            (1.0, 10_000.0, 1.0),
            move |n, typing| {
                let Some(n) = n else {
                    return Err("Type a number.".into());
                };
                s.change_layout(what, typing, |l| put(l, Size::Fixed(n)))
            },
        );
        column([pick, number])
            .spacing(4.0)
            .cross(CrossAlign::Stretch)
            .into()
    };

    let s = studio.clone();
    let max = number_field_of(
        studio,
        "layout:max",
        "Widest",
        shared(nodes, |n| n.layout.max_width)
            .map(|m| m.map_or(Value::Empty, Value::Number))
            .as_ref(),
        "No limit",
        (1.0, 10_000.0, 10.0),
        move |n, typing| s.change_layout("max", typing, |l| l.max_width = n),
    );
    let mut sections = vec![section(
        studio,
        "Size",
        vec![
            row(
                "Width",
                "Content: as wide as what is in it. Fill: take the room that is left. Fixed: \
                 always the same.",
                &|l| l.width == Size::Hug,
                |l| l.width = Size::Hug,
                size(true),
            ),
            row(
                "Height",
                "Content: as high as what is in it. Fill: take the room that is left. Fixed: \
                 always the same.",
                &|l| l.height == Size::Hug,
                |l| l.height = Size::Hug,
                size(false),
            ),
            row(
                "Widest",
                "Never wider than this, for example for a form in a wide window.",
                &|l| l.max_width.is_none(),
                |l| l.max_width = None,
                max,
            ),
        ],
    )];

    let holds = nodes
        .iter()
        .all(|n| catalog::component(&n.kind).is_some_and(|s| s.is_container()));
    if holds {
        sections.push(section(
            studio,
            "Contents",
            contents_rows(studio, nodes, &row),
        ));
    }

    let padding = shared(nodes, |n| n.layout.padding);
    let same = padding.filter(|p| *p == Edges::all(p.top)).map(|p| p.top);
    let s = studio.clone();
    let all = space_popup(studio, "Space inside", same, move |steps| {
        s.set_layout(move |l| l.padding = Edges::all(steps));
    });
    let mut look = vec![row(
        "Space inside",
        "The room between the edge and what is in it, on all sides.",
        &|l| l.padding == Edges::default(),
        |l| l.padding = Edges::default(),
        all,
    )];
    type Side = (&'static str, fn(&Edges) -> f64, fn(&mut Edges, f64));
    let sides: [Side; 4] = [
        ("Left", |e| e.left, |e, v| e.left = v),
        ("Right", |e| e.right, |e, v| e.right = v),
        ("Top", |e| e.top, |e, v| e.top = v),
        ("Bottom", |e| e.bottom, |e, v| e.bottom = v),
    ];
    let pairs = sides.chunks(2).map(|pair| {
        let two = pair.iter().map(|(title, get, put)| {
            let (s, put) = (studio.clone(), *put);
            let control = space_popup(
                studio,
                &format!("Space inside, {}", title.to_lowercase()),
                shared(nodes, |n| get(&n.layout.padding)),
                move |steps| s.set_layout(move |l| put(&mut l.padding, steps)),
            );
            View::from(expanded(inner(title, control)))
        });
        View::from(pad(
            edges(0.0, 18.0, 0.0, 100.0),
            silka::prelude::row(two)
                .spacing(6.0)
                .cross(CrossAlign::Start),
        ))
    });
    look.extend(pairs);

    let s = studio.clone();
    let background = shared(nodes, |n| n.layout.background.clone().unwrap_or_default());
    look.push(row(
        "Background",
        "The color behind it.",
        &|l| l.background.is_none(),
        |l| l.background = None,
        color_field(
            studio,
            "layout:background",
            "Background",
            background.as_deref().unwrap_or(""),
            background.is_none(),
            move |color, typing| {
                s.change_layout("background", typing, |l| {
                    l.background = color.map(str::to_string);
                })
            },
        ),
    ));
    let radius = shared(nodes, |n| n.layout.radius.clone().unwrap_or_default());
    let shown = match &radius {
        None => MIXED,
        Some(key) => style::RADII
            .iter()
            .find(|(k, _)| k == key)
            .map_or("Default", |(_, title)| title),
    };
    let (s, now) = (studio.clone(), radius.clone().unwrap_or_default());
    look.push(row(
        "Corners",
        "How round the corners are.",
        &|l| l.radius.is_none(),
        |l| l.radius = None,
        popup_button(
            studio,
            "Corners",
            body(shown),
            shown,
            move || {
                style::RADII
                    .iter()
                    .map(|(k, title)| item(*k, *title).radio(*k == now).into())
                    .collect()
            },
            move |key| {
                let key = key.to_string();
                s.set_layout(move |l| l.radius = Some(key.clone()));
            },
        )
        .into(),
    ));
    sections.push(section(studio, "Space and look", look));
    sections
}

type LayoutRow<'a> =
    dyn Fn(&'static str, &str, &dyn Fn(&Layout) -> bool, fn(&mut Layout), View) -> View + 'a;

/// How a container places what is in it.
fn contents_rows(studio: &Studio, nodes: &[Node], row: &LayoutRow<'_>) -> Vec<View> {
    let s = studio.clone();
    let gap = space_popup(
        studio,
        "Between",
        shared(nodes, |n| n.layout.gap),
        move |steps| s.set_layout(move |l| l.gap = steps),
    );
    let align = shared(nodes, |n| n.layout.align);
    let aligns = [
        (Align::Start, "Start"),
        (Align::Center, "Center"),
        (Align::End, "End"),
        (Align::Stretch, "Stretch"),
    ];
    let justify = shared(nodes, |n| n.layout.justify);
    let justifies = [
        (Justify::Start, "At the start"),
        (Justify::Center, "In the middle"),
        (Justify::End, "At the end"),
        (Justify::SpaceBetween, "Space between them"),
        (Justify::SpaceAround, "Space around them"),
        (Justify::SpaceEvenly, "Even space everywhere"),
    ];
    let align_control = title_popup(studio, "Across", &aligns, align, |l, v| l.align = v);
    let justify_control = title_popup(studio, "Along", &justifies, justify, |l, v| l.justify = v);
    vec![
        row(
            "Between",
            "The room between the components in it.",
            &|l| l.gap == 0.0,
            |l| l.gap = 0.0,
            gap,
        ),
        row(
            "Along",
            "Where the components go when there is room left: in a row from left to right, in a \
             column from top to bottom.",
            &|l| l.justify == Justify::Start,
            |l| l.justify = Justify::Start,
            justify_control,
        ),
        row(
            "Across",
            "Where they go in the other direction. Stretch makes them as large as the container.",
            &|l| l.align == Align::Start,
            |l| l.align = Align::Start,
            align_control,
        ),
    ]
}

/// A menu for a choice of the layout.
fn title_popup<T: Copy + PartialEq + 'static, const N: usize>(
    studio: &Studio,
    label: &str,
    options: &[(T, &'static str); N],
    value: Option<T>,
    put: fn(&mut Layout, T),
) -> View {
    let options = *options;
    let shown = options
        .iter()
        .find(|(v, _)| Some(*v) == value)
        .map_or(MIXED, |(_, title)| title);
    let s = studio.clone();
    popup_button(
        studio,
        label,
        body(shown),
        shown,
        move || {
            options
                .iter()
                .map(|(v, title)| item(*title, *title).radio(Some(*v) == value).into())
                .collect()
        },
        move |chosen| {
            if let Some((v, _)) = options.iter().find(|(_, title)| *title == chosen) {
                let v = *v;
                s.set_layout(move |l| put(l, v));
            }
        },
    )
    .into()
}
