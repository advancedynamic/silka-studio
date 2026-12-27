//! Where formulas are written.
//!
//! Every field that takes a formula, or a text with formulas in it, is made by
//! [`formula_field`]. It suggests names and functions, shows what comes out
//! with the example rows, and offers to choose a condition instead of writing
//! it.

pub(crate) mod conditions;
mod listen;
pub mod live;
pub(crate) mod suggest;

use std::rc::Rc;

use silka::core::access::AccessRole;
use silka::core::input::{KeyCode, KeyEvent, NamedKey};
use silka::core::view::pad;
use silka::paint::Insets;
use silka::prelude::*;
use silka::widgets::scroll_view::{use_scroll_handle, ScrollHandle};
use silka::widgets::text_field::ArrowKeys;
use studio_model::catalog::{self, Editor};
use studio_model::document::{Formula, NodeId, PageId, Value};
use studio_model::editor::Edit;
use studio_model::formula::{parse, parse_template};
use studio_model::names::{names_at, NameInfo, NamePlace};

use self::conditions::Conditions;
pub(crate) use self::listen::listen;
use self::suggest::{Group, Offer};
use crate::area::area;
use crate::assistant::FormulaWish;
use crate::icons::{tool_icon, Tool};
use crate::kit::*;
use crate::studio::Studio;

pub type Apply = Rc<dyn Fn(&str) -> Result<(), String>>;

/// What is typed in the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaKind {
    /// A formula without the leading `=`.
    Formula,
    /// Words in which `{name}` is worked out; with a leading `=` the whole of
    /// it is a formula.
    Text,
    /// The same over several lines.
    LongText,
}

/// The place in the project the formula is for. It decides which names can be
/// used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FormulaPlace {
    pub page: Option<PageId>,
    pub node: Option<NodeId>,
    /// Worked out for every row, as in [`NamePlace::per_row`].
    pub per_row: bool,
    pub in_action: bool,
    pub in_request: bool,
}

impl FormulaPlace {
    /// The names that can be used here.
    pub fn names(&self, studio: &Studio) -> Vec<NameInfo> {
        studio
            .peek(|project| {
                names_at(
                    project,
                    NamePlace {
                        page: self.page.as_ref(),
                        node: self.node.as_ref(),
                        per_row: self.per_row,
                        in_action: self.in_action,
                        in_request: self.in_request,
                    },
                )
            })
            .unwrap_or_default()
    }
}

pub struct FormulaInput {
    /// The name of the field for undo and for what is being typed. Unique in
    /// the window.
    pub field: String,
    /// What a screen reader says.
    pub label: String,
    /// The text as it is in the project.
    pub saved: String,
    pub placeholder: String,
    pub kind: FormulaKind,
    pub place: FormulaPlace,
}

/// What is wrong with the text, in words for the user.
pub fn formula_error(kind: FormulaKind, text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let result = match (kind, text.strip_prefix('=')) {
        (FormulaKind::Formula, _) => parse(text).map(drop),
        (_, Some(formula)) => parse(formula).map(drop),
        (_, None) => parse_template(text).map(drop),
    };
    result.err().map(|error| error.message)
}

/// The list under the field that is open.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Helper {
    field: String,
    /// Where the cursor is, in bytes.
    at: usize,
    /// Also what nothing was typed for.
    all: bool,
    /// The line the arrow keys are on.
    marked: Option<usize>,
}

/// The field. `apply` gets the text after every key and changes the project, or
/// says why it cannot.
///
/// Under it are the names that fit while somebody types, what the formula gives
/// with the example rows, or what is wrong and where.
pub fn formula_field(studio: &Studio, input: FormulaInput, apply: Apply) -> View {
    let (studio, input) = (studio.clone(), Rc::new(input));
    let key = format!("formula {}", input.field);
    component(key, move |_| field_view(&studio, &input, &apply))
}

/// Whether the formula answers a question with yes or no.
fn decides(studio: &Studio, input: &FormulaInput) -> bool {
    if input.kind != FormulaKind::Formula {
        return false;
    }
    let Some(key) = input.field.strip_prefix("prop:") else {
        return matches!(input.field.as_str(), "visible" | "enabled")
            || input.field.starts_with("condition:");
    };
    if key == "filter" {
        return true;
    }
    let kind = studio.peek(|project| {
        let (_, node) = project.node(input.place.node.as_ref()?)?;
        let prop = catalog::component(&node.kind)?.prop(key)?;
        Some(matches!(prop.editor, Editor::Switch))
    });
    kind.flatten().unwrap_or_default()
}

/// Whether the field is for one value that usually comes from the data, as the
/// number in a key figure.
fn wants_value(studio: &Studio, input: &FormulaInput) -> bool {
    let kind = studio.peek(|project| {
        let key = input.field.strip_prefix("prop:")?;
        let (_, node) = project.node(input.place.node.as_ref()?)?;
        let prop = catalog::component(&node.kind)?.prop(key)?;
        Some(prop.editor == Editor::Formula && !prop.per_row)
    });
    kind.flatten().unwrap_or_default()
}

/// Puts a whole formula in a component that writes its number in some way, and
/// makes that way fit: the nights of all bookings are no amount of money, which
/// the example was. `false` when the component has no such choice.
fn put_figure(studio: &Studio, input: &FormulaInput, offer: &Offer) -> bool {
    const FORMAT: &str = "format";
    let edits = studio.peek(|project| {
        let key = input.field.strip_prefix("prop:")?;
        let (page, node) = project.node(input.place.node.as_ref()?)?;
        catalog::component(&node.kind)?.prop(FORMAT)?;
        let (page, id) = (page.id.clone(), node.id.clone());
        let mut edits = vec![Edit::SetProp {
            page: page.clone(),
            node: id.clone(),
            key: key.into(),
            value: Value::Formula(Formula::new(&offer.detail)),
        }];
        let (key, node_id) = (FORMAT.to_string(), id);
        let currency = Value::text("currency");
        if offer.is_money() {
            edits.push(Edit::SetProp {
                page,
                node: node_id,
                key,
                value: currency,
            });
        } else if node.prop(FORMAT) == currency {
            edits.push(Edit::ClearProp {
                page,
                node: node_id,
                key,
            });
        }
        Some(edits)
    });
    let Some(edits) = edits.flatten() else {
        return false;
    };
    studio.draft.set(None);
    studio.edit_all("Choose a value", edits).is_some()
}

fn field_view(studio: &Studio, input: &Rc<FormulaInput>, apply: &Apply) -> View {
    let kind = input.kind;
    let field = input.field.clone();
    // Asked for always, because the list that uses it is not always there.
    let scroll = use_scroll_handle();
    let (shown, refused) = studio.draft_of(&field, input.saved.clone());
    let open = studio.actions.helper;
    let helper = open.with(|h| h.clone().filter(|h| h.field == field));
    let conditions = studio
        .actions
        .conditions
        .with(|c| c.clone().filter(|(own, _)| *own == field));

    let mut offers = Vec::new();
    if let Some(helper) = &helper {
        let names = input.place.names(studio);
        offers = suggest::offers(kind, &shown, helper.at, &names, helper.all);
        if helper.all && suggest::is_example(&shown) && wants_value(studio, input) {
            let ready = studio
                .peek(|project| suggest::ready_made(kind, &shown, project))
                .unwrap_or_default();
            offers.splice(0..0, ready);
        }
        // What is already there in full is no suggestion.
        offers.retain(|offer| offer.put_in(kind, &shown).0 != shown);
    }
    let marked = helper
        .as_ref()
        .filter(|_| !offers.is_empty())
        .map(|h| h.marked.unwrap_or_default().min(offers.len() - 1));
    let offers = Rc::new(offers);

    let typed: Rc<dyn Fn(&str)> = {
        let (studio, apply, key) = (studio.clone(), apply.clone(), field.clone());
        Rc::new(move |text: &str| studio.typed(&key, text, || apply(text)))
    };
    let take: Rc<dyn Fn(usize)> = {
        let (offers, text, typed, key) =
            (offers.clone(), shown.clone(), typed.clone(), field.clone());
        let (own, input) = (studio.clone(), input.clone());
        Rc::new(move |index| {
            let Some(offer) = offers.get(index) else {
                return;
            };
            let (new, at) = offer.put_in(kind, &text);
            if offer.group == Group::Ready && put_figure(&own, &input, offer) {
                open.set(None);
                return;
            }
            typed(&new);
            open.set(offer.goes_on.then(|| Helper {
                field: key.clone(),
                at,
                all: false,
                marked: None,
            }));
        })
    };
    let on_change = {
        let (old, typed, key) = (shown.clone(), typed.clone(), field.clone());
        let conditions = studio.actions.conditions;
        move |text: &str| {
            let at = suggest::cursor_after(&old, text);
            conditions.set_if_changed(None);
            typed(text);
            open.set(Some(Helper {
                field: key.clone(),
                at,
                all: false,
                marked: None,
            }));
        }
    };

    let names_button = {
        let (key, at, is_open) = (field.clone(), shown.len(), helper.is_some());
        let conditions = studio.actions.conditions;
        icon_tool(
            small_icon(IconName::ChevronDown).size_raw(11.0),
            &format!("Names for {}", input.label),
            true,
        )
        .expanded(is_open)
        .on_press(move |_| {
            conditions.set_if_changed(None);
            open.set((!is_open).then(|| Helper {
                field: key.clone(),
                at,
                all: true,
                marked: None,
            }));
        })
    };

    let control: View = if kind == FormulaKind::LongText {
        let area = text_area(shown.clone())
            .key(field.clone())
            .label(input.label.clone())
            .placeholder(input.placeholder.clone())
            .rows(4)
            .padding(Insets::symmetric(7.0, 4.0))
            .corners(active_theme().corners(5.0))
            .on_change(on_change);
        row([View::from(expanded(area)), names_button.into()])
            .spacing(2.0)
            .cross(CrossAlign::Start)
            .into()
    } else {
        let done = studio.clone();
        let (enter, caret_field) = (take.clone(), field.clone());
        let mut typed = crate::kit::input(shown.clone(), &input.label)
            .key(field.clone())
            .placeholder(input.placeholder.clone())
            .arrow_keys(ArrowKeys::Bubble)
            .on_change(on_change)
            .on_caret(move |at| {
                open.update(|h| {
                    if let Some(h) = h.as_mut().filter(|h| h.field == caret_field) {
                        h.at = at;
                    }
                });
            })
            .on_submit(move |_| match marked {
                Some(index) => enter(index),
                None => {
                    open.set_if_changed(None);
                    done.finish_typing();
                }
            });
        if kind == FormulaKind::Formula {
            typed = typed.leading(
                tool_icon(Tool::Formula)
                    .size_raw(14.0)
                    .color(ColorToken::Accent),
            );
        }
        row([View::from(expanded(typed)), names_button.into()])
            .spacing(2.0)
            .cross(CrossAlign::Center)
            .into()
    };

    let mut parts = vec![control];
    if let (Some(marked), Some(_)) = (marked, &helper) {
        parts.push(list(studio, input, &offers, marked, &take, apply, &scroll));
    } else if let Some((_, now)) = conditions {
        parts.push(conditions::builder(studio, input, apply, now));
        parts.push(outcome(studio, input, &shown, refused));
    } else {
        parts.push(outcome(studio, input, &shown, refused));
        if decides(studio, input) {
            parts.extend(offer_conditions(studio, input, &shown));
        }
    }
    let count = offers.len();
    let keys = move |key: &KeyEvent| {
        let Some(now) = marked else {
            if key.code.is(NamedKey::ArrowDown) && helper.is_none() {
                open.set(Some(Helper {
                    field: field.clone(),
                    at: shown.len(),
                    all: true,
                    marked: None,
                }));
                return true;
            }
            return false;
        };
        let to = match &key.code {
            KeyCode::Named(NamedKey::ArrowDown) => (now + 1) % count,
            KeyCode::Named(NamedKey::ArrowUp) => (now + count - 1) % count,
            KeyCode::Named(NamedKey::Escape) => {
                open.set(None);
                return true;
            }
            _ => return false,
        };
        open.update(|h| {
            if let Some(h) = h {
                h.marked = Some(to);
            }
        });
        true
    };
    listen(stretched(parts), keys)
}

/// A box under a field.
pub(crate) fn boxed(inside: View) -> View {
    let t = active_theme();
    let fill = match t.appearance {
        Appearance::Light => silka::paint::Color::WHITE,
        Appearance::Dark => silka::paint::Color::hex(0x323236),
    };
    pad(
        edges(3.0, 0.0, 2.0, 0.0),
        stack([crate::area::filled(inside)])
            .background(fill)
            .border(1.0, line_color(&t))
            .corners(t.corners(6.0))
            .clip(),
    )
    .into()
}

const LINE: f32 = 22.0;
const TITLE: f32 = 20.0;

/// The names and functions that fit.
fn list(
    studio: &Studio,
    input: &FormulaInput,
    offers: &Rc<Vec<Offer>>,
    marked: usize,
    take: &Rc<dyn Fn(usize)>,
    apply: &Apply,
    scroll: &ScrollHandle,
) -> View {
    let t = active_theme();
    let mut lines: Vec<View> = Vec::new();
    let (mut group, mut height, mut from) = (None, 0.0, 0.0);
    for (i, offer) in offers.iter().enumerate() {
        if group != Some(offer.group) {
            group = Some(offer.group);
            height += TITLE;
            lines.push(high(
                TITLE,
                pad(
                    edges(5.0, 8.0, 0.0, 8.0),
                    small(offer.group.title()).font_semibold(),
                ),
            ));
        }
        if i == marked {
            from = height;
        }
        height += LINE;
        let fill = if i == marked {
            chosen_color(&t)
        } else {
            invisible()
        };
        let take = take.clone();
        let title = body(offer.title.clone()).size(12.0);
        let detail = if offer.group == Group::Functions {
            String::new()
        } else {
            offer.detail.clone()
        };
        lines.push(
            area(
                offer.title.clone(),
                high(
                    LINE,
                    row([title.into(), cut(faint(detail).size(11.0))])
                        .spacing(8.0)
                        .cross(CrossAlign::Center)
                        .padding(edges(0.0, 8.0, 0.0, 8.0)),
                ),
            )
            .role(AccessRole::MenuItem)
            .selected(i == marked)
            .radius(0.0)
            .colors(fill, t.color.surface_hover, t.color.surface_hover)
            .on_press(move |_| take(i))
            .into(),
        );
    }
    let room = height.min(200.0);
    let (top, seen) = (scroll.offset(), scroll.extent());
    if seen > 0.0 && (from < top || from + LINE > top + seen) {
        scroll.jump_to((from - room / 2.0).max(0.0));
    }
    let mut parts = vec![high(
        room,
        scroll_view(stretched(lines))
            .handle(scroll)
            .focusable(false),
    )];
    if let Some(offer) = offers.get(marked) {
        parts.push(divider().color_raw(line_color(&t)).into());
        parts.push(pad(edges(4.0, 8.0, 4.0, 8.0), small(&offer.detail)).into());
    }
    // Only one dialog can be open, and the assistant needs it.
    if studio.dialog.with(Option::is_none) {
        let (ask, wish) = (studio.clone(), wish(studio, input, apply));
        parts.push(divider().color_raw(line_color(&t)).into());
        parts.push(link_line("Describe it in words…", move || {
            ask.actions.helper.set(None);
            ask.ask_formula(wish.clone());
        }));
    }
    boxed(stretched(parts))
}

fn wish(studio: &Studio, input: &FormulaInput, apply: &Apply) -> FormulaWish {
    let (shown, _) = studio.draft_of(&input.field, input.saved.clone());
    let (own, apply) = (studio.clone(), apply.clone());
    let is_text = input.kind != FormulaKind::Formula;
    FormulaWish {
        place: input.place.clone(),
        current: shown.trim_start_matches('=').to_string(),
        yes_or_no: decides(studio, input),
        apply: Rc::new(move |formula: &str| {
            own.finish_typing();
            own.draft.set(None);
            if is_text {
                apply(&format!("={formula}"))
            } else {
                apply(formula)
            }
        }),
    }
}

/// Words to press that look like what they do.
pub(crate) fn link_line(words: &str, press: impl Fn() + 'static) -> View {
    area(
        words,
        high(
            LINE,
            pad(
                edges(0.0, 8.0, 0.0, 8.0),
                align_start(body(words).size(12.0).text_color(ColorToken::Accent)),
            ),
        ),
    )
    .radius(4.0)
    .on_press(move |_| press())
    .into()
}

fn offer_conditions(studio: &Studio, input: &FormulaInput, shown: &str) -> Option<View> {
    let now = Conditions::read(shown)?;
    let words = if shown.trim().is_empty() {
        "Choose a condition…"
    } else {
        "Change the condition…"
    };
    let (open, field) = (studio.actions.conditions, input.field.clone());
    Some(link_line(words, move || {
        open.set(Some((field.clone(), now.clone())));
    }))
}

/// What the formula gives now, or what is wrong with it.
fn outcome(studio: &Studio, input: &FormulaInput, text: &str, refused: Option<String>) -> View {
    if let Some(refused) = refused {
        return pad(edges(3.0, 0.0, 2.0, 2.0), problem_text(refused)).into();
    }
    let result = studio
        .peek(|project| live::try_out(project, &input.place, input.kind, text))
        .flatten();
    match result {
        None => gap(0.0, 0.0),
        Some(Ok(value)) => pad(
            edges(3.0, 0.0, 2.0, 2.0),
            small(format!("Now: {}", live::in_words(&value))),
        )
        .into(),
        Some(Err(error)) => pad(
            edges(3.0, 0.0, 2.0, 2.0),
            stretched([
                place_of_error(text, error.start, error.end),
                problem_text(error.message).into(),
            ]),
        )
        .into(),
    }
}

/// The formula once more with the wrong part in red.
fn place_of_error(text: &str, start: usize, end: usize) -> View {
    let floor = |mut at: usize| {
        at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let (start, end) = (floor(start), floor(end.max(start)));
    let before: String = text[..start].chars().rev().take(18).collect();
    let before: String = before.chars().rev().collect();
    let cut_off = if before.len() < start { "…" } else { "" };
    let wrong: String = text[start..end].chars().take(24).collect();
    let wrong = if wrong.trim().is_empty() {
        "▲".to_string()
    } else {
        wrong
    };
    let after: String = text[end..].chars().take(18).collect();
    row([
        View::from(small(format!("{cut_off}{before}")).single_line()),
        problem_text(wrong).font_semibold().single_line().into(),
        small(after).single_line().into(),
    ])
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_field_checks_its_own_way() {
        use FormulaKind::*;
        assert_eq!(formula_error(Formula, " "), None);
        assert_eq!(formula_error(Formula, "price * 2"), None);
        assert!(formula_error(Formula, "price *").is_some());
        assert_eq!(formula_error(Text, "price *"), None, "only words");
        assert!(formula_error(Text, "=price *").is_some());
        assert!(formula_error(LongText, "Hello {name").is_some());
    }
}
