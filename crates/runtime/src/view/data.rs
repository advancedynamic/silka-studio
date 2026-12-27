//! Tables and lists.

use std::cell::Cell;
use std::rc::Rc;

use silka::core::access::{AccessNode, AccessRole};
use silka::core::input::{FocusPolicy, HitBehavior};
use silka::core::scheduler::Dirty;
use silka::core::signals::{untracked, use_signal, Signal};
use silka::core::tree::{LayoutCtx, PaintCtx, RenderNode};
use silka::core::view::{item, pad, Builder, ViewNode};
use silka::paint::{Insets, Point, Size as Points};
use silka::prelude::*;
use silka::theme::ControlToken;
use silka::widgets::table::{CellAlign, SortDirection};
use studio_model::formula::{pick_rows, sort_order, RowPick};
use studio_model::{ColumnAlign, Value};

use super::look::{badge_of, label_text, spinner};
use super::navigation::low;
use super::{in_line, node, number_of, text_of, truthy, visible_children, with_watchers};
use crate::live::{Window, PART};
use crate::parts::{Part, Prop, TableColumn};
use crate::scope::Names;
use crate::session::{put, Place, Session};

/// The rows a component shows.
pub(crate) struct Rows {
    pub all: Rc<Vec<Value>>,
    /// The places in `all` of the rows that are shown, in their order.
    pub places: Vec<usize>,
    pub loading: bool,
    pub problem: String,
    /// The data source, when it is one.
    pub source: Option<String>,
    pub key_field: String,
    /// What people have to know about them, for example that some are missing.
    pub notice: String,
}

impl Rows {
    fn row(&self, shown: usize) -> Option<&Value> {
        self.all.get(*self.places.get(shown)?)
    }

    /// What tells the row from the others: its key, else its place.
    fn key(&self, shown: usize) -> String {
        let place = self.places.get(shown).copied().unwrap_or(shown);
        let key = self.row(shown).and_then(|row| row.field(&self.key_field));
        match key {
            Some(key) if !key.is_empty() => key.to_text(),
            _ => format!("#{place}"),
        }
    }

    /// Where a selected record is among the shown rows.
    fn find(&self, selected: &Value) -> Option<usize> {
        if selected.is_empty() {
            return None;
        }
        let key = selected
            .field(&self.key_field)
            .filter(|key| !key.is_empty());
        (0..self.places.len()).find(|at| {
            self.row(*at).is_some_and(|row| match key {
                Some(key) => row.field(&self.key_field) == Some(key),
                None => row == selected,
            })
        })
    }
}

impl Session {
    /// All rows of the `source` of a component.
    pub(crate) fn rows_of(&self, part: &Part, place: &Place) -> Rows {
        let mut rows = Rows {
            all: Rc::default(),
            places: Vec::new(),
            loading: false,
            problem: String::new(),
            source: self.source_name(part),
            key_field: "id".into(),
            notice: String::new(),
        };
        if let Some(name) = rows.source.clone() {
            let loaded = self.project();
            if let Some(definition) = loaded.project.source(&name) {
                rows.key_field.clone_from(&definition.key_field);
                if self.is_design() {
                    let examples = definition.design_rows().iter().cloned();
                    rows.all = Rc::new(examples.map(Value::Record).collect());
                }
            }
            if let Some(source) = self.source_on_screen(&name).filter(|_| !self.is_design()) {
                rows.all = source.rows.get();
                rows.loading = source.loading.get();
                rows.problem = source.error.get();
                if source.cut.get() && !rows.all.is_empty() {
                    let here = self.format(&Value::from(rows.all.len() as f64), "integer");
                    rows.notice = match source.total.get() {
                        Some(total) => format!(
                            "Only the first {here} of {} rows are used here.",
                            self.format(&Value::from(total as f64), "integer")
                        ),
                        None => format!("Only the first {here} rows are used here."),
                    };
                }
            }
            return rows;
        }
        if let Some(Prop::Fixed(Value::Text(name))) = part.prop("source") {
            if !name.trim().is_empty() {
                rows.problem = format!(
                    "There is no data source “{}” any more. Choose another one for this.",
                    name.trim()
                );
                return rows;
            }
        }
        rows.all = match self.try_prop(part, place, "source") {
            Ok(Value::List(items)) => Rc::new(items),
            Ok(record @ Value::Record(_)) => Rc::new(vec![record]),
            _ => Rc::default(),
        };
        rows
    }

    /// The rows after searching, filtering and sorting.
    pub(crate) fn shown_rows(&self, part: &Part, place: &Place) -> Rows {
        let mut rows = self.rows_of(part, place);
        // A filter that asks how many rows the same table shows.
        if self.0.resolving.borrow().contains(&part.id) {
            return rows;
        }
        self.0.resolving.borrow_mut().push(part.id.clone());
        let names = Names::at(self, place);
        let search = text_of(self, part, place, "search");
        let sort_by = text_of(self, part, place, "sort_by");
        let filter = part.prop("filter").and_then(Prop::expr);
        let picked = pick_rows(
            &rows.all,
            &RowPick {
                search: search.trim(),
                filter,
                sort_by: &sort_by,
                descending: truthy(self, part, place, "descending"),
            },
            &names,
        );
        self.0.resolving.borrow_mut().pop();
        match picked {
            Ok(places) => rows.places = places,
            Err(error) => rows.problem = format!("The filter does not work: {}", error.message),
        }
        rows
    }

    /// The signal with the selected row of a table or list.
    fn selection(&self, part: &Part, place: &Place, rows: &Rows) -> Option<Signal<Value>> {
        if self.is_design() {
            return None;
        }
        match rows.source.as_deref().and_then(|name| self.source(name)) {
            Some(source) => Some(source.selected),
            None => place.key(part).map(|key| self.pick(&key)),
        }
    }
}

/// What is shown instead of rows: that they are loading, why they are not
/// there, or that there are none.
pub(super) fn empty_box(
    session: &Session,
    source: &Option<String>,
    loading: bool,
    problem: &str,
    empty: &str,
) -> View {
    let t = active_theme();
    if !problem.is_empty() {
        let mut parts = vec![
            icon(IconName::Warning)
                .lg()
                .decorative()
                .color(ColorToken::Warning)
                .into(),
            label_text(problem, FontToken::Callout, ColorToken::SecondaryLabel),
        ];
        if let Some(name) = source.clone() {
            let session = session.clone();
            let height = t.control_of(ControlToken::Md);
            parts.push(
                constrained(
                    BoxConstraints::new(0.0, f32::INFINITY, height, height),
                    button_variant("Try again", ButtonVariant::Secondary)
                        .on_press(move || session.refresh(&name, |_| {})),
                )
                .into(),
            );
        }
        return center(pad(
            Insets::all(t.space(4.0)),
            column(parts)
                .cross(CrossAlign::Center)
                .spacing(t.space(2.0)),
        ))
        .into();
    }
    if loading {
        return center(spinner("Loading", SpaceToken::S5, session.is_design())).into();
    }
    center(pad(
        Insets::all(t.space(4.0)),
        label_text(empty, FontToken::Callout, ColorToken::SecondaryLabel),
    ))
    .into()
}

/// The columns, or one for every field when nobody chose any.
fn columns_of(part: &Part, rows: &Rows, session: &Session) -> Vec<(String, TableColumn)> {
    let own = part.columns.iter().map(|column| {
        let title = if column.column.title.is_empty() {
            column.column.field.clone()
        } else {
            column.column.title.clone()
        };
        let copy = TableColumn {
            column: column.column.clone(),
            value: column.value.clone(),
        };
        (title, copy)
    });
    let own: Vec<_> = own.collect();
    if !own.is_empty() {
        return own;
    }
    let loaded = session.project();
    let definition = rows
        .source
        .as_ref()
        .and_then(|name| loaded.project.source(name));
    let mut fields: Vec<(String, String)> = definition
        .map(|definition| {
            definition
                .fields
                .iter()
                .map(|field| {
                    let title = if field.title.is_empty() {
                        titled(&field.name)
                    } else {
                        field.title.clone()
                    };
                    (field.name.clone(), title)
                })
                .collect()
        })
        .unwrap_or_default();
    if fields.is_empty() {
        let first = rows.all.first().and_then(Value::as_record);
        fields = first
            .into_iter()
            .flat_map(|record| record.keys())
            .map(|name| (name.clone(), titled(name)))
            .collect();
    }
    fields
        .into_iter()
        .map(|(field, title)| {
            let column = TableColumn {
                column: studio_model::Column::new(field, title.clone()),
                value: None,
            };
            (title, column)
        })
        .collect()
}

/// `first_name` → `First name`
fn titled(name: &str) -> String {
    let text = name.replace(['_', '-'], " ");
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn cell_value(session: &Session, place: &Place, column: &TableColumn, row: &Value) -> Value {
    match &column.value {
        Some(prop) => prop
            .get(&Names::at(session, place).with_item(Some(row)))
            .unwrap_or_default(),
        None => row
            .at_path(&column.column.field)
            .cloned()
            .unwrap_or_default(),
    }
}

pub(super) fn table_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let state = use_table_state();
    let page = use_signal(|| 1_usize);
    let asked = use_signal(|| (String::new(), None));
    // Only one part of a long list at a time.
    let size = number_of(session, part, place, "page_size").unwrap_or(0.0);
    let size = size.max(0.0) as usize;
    let live = live_table(session, part, place, state.sort(), page, size);
    let from_server = live.is_some();
    let (mut rows, server_pages) = live.unwrap_or_else(|| {
        let rows = session.shown_rows(part, place);
        (rows, (1, 1))
    });
    let columns = Rc::new(columns_of(part, &rows, session));

    // A click on a title sorts, until the next one.
    if let Some(sort) = state.sort().filter(|_| !from_server) {
        if let Some((_, column)) = columns.get(sort.column) {
            let values: Vec<Value> = rows
                .all
                .iter()
                .map(|row| cell_value(session, place, column, row))
                .collect();
            rows.places
                .sort_by(|a, b| sort_order(&values[*a], &values[*b]));
            if sort.direction == SortDirection::Descending {
                rows.places.reverse();
            }
        }
    }

    let pages = if from_server {
        server_pages.1
    } else if size == 0 {
        1
    } else {
        rows.places.len().div_ceil(size).max(1)
    };
    let question = (
        text_of(session, part, place, "search"),
        state.sort().map(|sort| (sort.column, sort.direction)),
    );
    if !from_server && asked.peek_with(|old| *old != question) {
        // Other rows are looked at from the start.
        asked.set(question);
        put(page, 1);
    }
    let current = page.get().clamp(1, pages);
    if size > 0 && !from_server {
        let first = (current - 1) * size;
        rows.places = rows.places.iter().skip(first).take(size).copied().collect();
    }

    let selected = session.selection(part, place, &rows);
    if let Some(selected) = selected {
        let at = rows.find(&selected.get());
        if state.peek_selection().first() != at {
            match at {
                Some(at) => state.select_row(at),
                None => state.clear_selection(),
            }
        }
    }

    let rows = Rc::new(rows);
    let heads = columns
        .iter()
        .map(|(title, column)| {
            // A server cannot sort by what is worked out here.
            let sortable = !from_server || server_field(column).is_some();
            let head = col(title.clone()).sortable(sortable).min_width(60.0);
            let head = match column.column.width {
                Some(width) => head.fixed(width.max(24.0) as f32),
                None => head.flex(1.0),
            };
            match column.column.align {
                ColumnAlign::Center => head.align(CellAlign::Center),
                ColumnAlign::End => head.align(CellAlign::End),
                ColumnAlign::Start => head,
            }
        })
        .collect();
    let cell = {
        let (session, place) = (session.clone(), place.clone());
        let (rows, columns) = (rows.clone(), columns.clone());
        move |row: usize, column: usize| -> View {
            let (Some(record), Some((_, column))) = (rows.row(row), columns.get(column)) else {
                return text("").into();
            };
            let value = cell_value(&session, &place, column, record);
            let shown = session.format(&value, &column.column.format);
            if column.column.badge {
                return if shown.is_empty() {
                    text("").into()
                } else {
                    badge_of(&shown, "neutral", "soft")
                };
            }
            text(shown)
                .font(FontToken::Body)
                .text_color(ColorToken::Label)
                .single_line()
                .into()
        }
    };
    let empty = {
        let session = session.clone();
        let (source, problem, loading) = (rows.source.clone(), rows.problem.clone(), rows.loading);
        let searched = !rows.all.is_empty();
        let text = text_of(&session, part, place, "empty_text");
        move || {
            let loading = loading && !searched;
            empty_box(&session, &source, loading, &problem, &text)
        }
    };
    let select = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        let rows = rows.clone();
        move |at: Option<usize>| {
            let Some(selected) = selected else { return };
            let row = at.and_then(|at| rows.row(at)).cloned();
            put(selected, row.clone().unwrap_or_default());
            if row.is_some() {
                session.fire(&part, &place, "select", row);
            }
        }
    };
    let open = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        let rows = rows.clone();
        move |at: usize| {
            let (Some(selected), Some(row)) = (selected, rows.row(at).cloned()) else {
                return;
            };
            put(selected, row.clone());
            session.fire(&part, &place, "open", Some(row));
        }
    };
    let row_height = t.control_of(ControlToken::Md).max(t.space(7.0));
    let name = if part.name.is_empty() {
        "Table".to_string()
    } else {
        titled(&part.name)
    };
    let view = table(state, heads, rows.places.len(), cell)
        .label(name)
        .row_extent(row_height)
        .dense()
        .header_extent(row_height)
        .single_selection()
        .background(t.color.surface)
        .corners(t.corners_of(RadiusToken::Md))
        .border(1.0, t.color.separator)
        .separators(1.0)
        .empty(empty)
        .on_select(select)
        .on_activate(open);
    let view = noticed(view.into(), &rows.notice);
    if pages < 2 {
        return view;
    }
    column([
        View::from(item(view).grow(1.0).basis(0.0).shrink(1.0)),
        row([low(
            pagination(current, pages).on_change(move |to| page.set(to))
        )])
        .main(MainAlign::End)
        .into(),
    ])
    .cross(CrossAlign::Stretch)
    .spacing(t.space(2.0))
    .into()
}

/// The field a server can sort a column by.
fn server_field(column: &TableColumn) -> Option<String> {
    let field = column.column.field.trim();
    (column.value.is_none() && !field.is_empty() && !field.contains(['.', '[']))
        .then(|| field.into())
}

/// The part of a table on the screen as its database works it out, with the
/// page and how many there are. `None` when the rows are worked out here.
fn live_table(
    session: &Session,
    part: &Part,
    place: &Place,
    sort: Option<silka::widgets::table::SortBy>,
    page: Signal<usize>,
    size: usize,
) -> Option<(Rows, (usize, usize))> {
    let name = session.source_name(part)?;
    let size = if size == 0 { PART } else { size.min(1000) };
    let sort = sort.and_then(|sort| {
        let columns = columns_of(part, &session.head_of(part, place, &name), session);
        let field = server_field(&columns.get(sort.column)?.1)?;
        Some((field, sort.direction == SortDirection::Descending))
    });
    let total = session.live_total(part, place);
    let pages = |total: Option<usize>| total.map_or(usize::MAX, |all| all.div_ceil(size).max(1));
    let current = page.get().clamp(1, pages(total));
    let window = Window {
        sort,
        first: (current - 1) * size,
        size,
    };
    let (rows, live, first) = session.live_rows(part, place, Some(window))?;
    let current = first / size + 1;
    put(page, current);
    let last = match live.total.get() {
        Some(_) => pages(live.total.get()),
        // Without a number there is at least the next one.
        None => current + usize::from(live.more.get()),
    };
    Some((rows, (current, last)))
}

/// A table or list with a line of text below it.
pub(super) fn noticed(view: View, notice: &str) -> View {
    if notice.is_empty() {
        return view;
    }
    column([
        View::from(item(view).grow(1.0).basis(0.0).shrink(1.0)),
        label_text(notice, FontToken::Footnote, ColorToken::SecondaryLabel),
    ])
    .cross(CrossAlign::Stretch)
    .spacing(active_theme().space(1.0))
    .into()
}

// -- lists ------------------------------------------------------------------

/// The rows the height of a list row is measured with.
const PROBES: usize = 6;

/// The rows of a database a list shows. It has no pages.
const LIST_ROWS: usize = 1000;

/// What a row on the canvas can show at most.
const EXAMPLES: usize = 6;

pub(super) fn list_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let state = use_list_state();
    let height = use_signal(|| t.control_of(ControlToken::Row));
    let window = Window {
        sort: None,
        first: 0,
        size: LIST_ROWS,
    };
    let rows = match session.live_rows(part, place, Some(window)) {
        Some((mut rows, live, _)) => {
            if live.more.get() {
                rows.notice = format!(
                    "Only the first {} rows are shown. Search to find the others.",
                    session.format(&Value::from(rows.all.len() as f64), "integer")
                );
            }
            rows
        }
        None => session.shown_rows(part, place),
    };
    let rows = Rc::new(rows);
    let selected = session.selection(part, place, &rows);
    if let Some(selected) = selected {
        let at = rows.find(&selected.get());
        if untracked(|| state.selected()) != at {
            state.select(at);
        }
    }
    let dividers = truthy(session, part, place, "dividers");
    let empty_text = text_of(session, part, place, "empty_text");
    let row_view = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        let rows = rows.clone();
        move |at: usize| -> View {
            let Some(record) = rows.row(at) else {
                return text("").into();
            };
            let key = rows.key(at);
            let place = place.row(&part.id, key.clone(), record.clone());
            let (session, part) = (session.clone(), part.clone());
            component(format!("row {key}"), move |_| {
                row_content(&session, &part, &place)
            })
        }
    };

    if session.is_design() {
        if part.children.is_empty() {
            return super::look::drop_here(part);
        }
        let mut lines: Vec<View> = Vec::new();
        for at in 0..rows.places.len().clamp(0, EXAMPLES) {
            if at > 0 && dividers {
                lines.push(divider().into());
            }
            lines.push(row_view(at));
        }
        if lines.is_empty() {
            lines.push(empty_box(session, &None, false, "", &empty_text));
        }
        // What does not fit is cut off, as in the application.
        return framed_list(
            stack([column(lines).cross(CrossAlign::Stretch)])
                .expand()
                .clip(),
        );
    }

    let empty = {
        let session = session.clone();
        let rows = rows.clone();
        move || {
            let loading = rows.loading && rows.all.is_empty();
            empty_box(&session, &rows.source, loading, &rows.problem, &empty_text)
        }
    };
    let select = {
        let (session, part, place) = (session.clone(), part.clone(), place.clone());
        let rows = rows.clone();
        move |at: Option<usize>| {
            let Some(selected) = selected else { return };
            let row = at.and_then(|at| rows.row(at)).cloned();
            put(selected, row.clone().unwrap_or_default());
            if row.is_some() {
                session.fire(&part, &place, "select", row);
            }
        }
    };
    let view = list(state, rows.places.len(), row_view.clone())
        .label(if part.name.is_empty() {
            "List".to_string()
        } else {
            titled(&part.name)
        })
        .item_extent(height.get())
        .dense()
        .separators(if dividers { 1.0 } else { 0.0 })
        .background(t.color.surface)
        .corners(t.corners_of(RadiusToken::Md))
        .border(1.0, t.color.separator)
        .empty(empty)
        .on_select(select);
    let probes: Vec<View> = (0..rows.places.len().min(PROBES))
        .map(|at| {
            let row_view = row_view.clone();
            component(format!("probe {at}"), move |_| row_view(at))
        })
        .collect();
    noticed(measured_rows(view.into(), probes, height), &rows.notice)
}

fn framed_list(content: impl Into<View>) -> View {
    let t = active_theme();
    pad(Insets::ZERO, content)
        .background(t.color.surface)
        .corners(t.corners_of(RadiusToken::Md))
        .border(1.0, t.color.separator)
        .into()
}

/// What is in one row of a list.
fn row_content(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let (children, watchers) = visible_children(session, part, place);
    let t = active_theme();
    let views: Vec<View> = children
        .iter()
        .map(|child| {
            let view = node(session, child, place, part.layout.align);
            in_line(child, silka::core::tree::Axis::Vertical, false, view)
        })
        .collect();
    let content = column(views)
        .spacing(t.space(part.layout.gap.max(0.0) as f32))
        .main(MainAlign::Center);
    let content = pad(super::insets(&part.layout), content);
    with_watchers(content.into(), watchers)
}

/// Every row of a list has the same height. Nobody can say it beforehand, so
/// the first rows are laid out once more, invisibly, and the tallest decides.
fn measured_rows(list: View, probes: Vec<View>, height: Signal<f32>) -> View {
    Builder::new(MeasureProps { height })
        .child(list)
        .children(
            probes
                .into_iter()
                .map(|probe| Builder::new(ProbeProps).child(probe)),
        )
        .into()
}

struct MeasureProps {
    height: Signal<f32>,
}

struct MeasureBox {
    height: Signal<f32>,
    told: Cell<f32>,
}

impl ViewNode for MeasureProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(MeasureBox {
            height: self.height,
            told: Cell::new(0.0),
        })
    }

    fn update(&self, node: &mut dyn RenderNode) -> Dirty {
        if let Some(node) = node.downcast_mut::<MeasureBox>() {
            node.height = self.height;
        }
        Dirty::NONE
    }
}

impl RenderNode for MeasureBox {
    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Points {
        let list = ctx.child(0);
        let size = ctx.layout_child(list, constraints);
        ctx.place_child(list, Point::ZERO);
        let mut tallest: f32 = 0.0;
        for index in 1..ctx.child_count() {
            let probe = ctx.child(index);
            let room = BoxConstraints::new(size.width, size.width, 0.0, f32::INFINITY);
            tallest = tallest.max(ctx.layout_child(probe, room).height);
            ctx.place_child(probe, Point::ZERO);
        }
        let tallest = tallest.ceil();
        if tallest > 0.0 && tallest != self.told.get() && self.height.is_alive() {
            self.told.set(tallest);
            put(self.height, tallest);
        }
        constraints.constrain(size)
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }
}

/// A row that takes part in the layout and in nothing else.
struct ProbeProps;

struct ProbeBox;

impl ViewNode for ProbeProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(ProbeBox)
    }

    fn update(&self, _: &mut dyn RenderNode) -> Dirty {
        Dirty::NONE
    }
}

impl RenderNode for ProbeBox {
    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Points {
        let child = ctx.child(0);
        let size = ctx.layout_child(child, constraints);
        ctx.place_child(child, Point::ZERO);
        size
    }

    fn paint(&self, _: &mut PaintCtx<'_>) {}

    fn hit_behavior(&self) -> HitBehavior {
        HitBehavior::Ignore
    }

    fn focus_policy(&self) -> FocusPolicy {
        FocusPolicy {
            skip_subtree: true,
            ..FocusPolicy::NONE
        }
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
        node.hidden = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_names_become_titles() {
        assert_eq!(titled("first_name"), "First name");
        assert_eq!(titled("élan"), "Élan");
        assert_eq!(titled(""), "");
    }
}
