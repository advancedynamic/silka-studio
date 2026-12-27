//! Tables of records, with an optional pager below.

use std::cmp::Ordering;
use std::rc::Rc;

use silka::prelude::*;
use silka::widgets::table::SortDirection;
use silka::widgets::TableState;

use super::controls::{nothing_here, shown};
use super::formula::{sort_order, Value};

/// What a table remembers: the scroll position, the part that is shown, and
/// the chosen row when the rows do not come from a data source.
#[derive(Clone, Copy)]
pub struct TableMemory {
    table: TableState,
    part: Signal<usize>,
    chosen: Signal<Value>,
}

impl TableMemory {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            table: TableState::new(rt),
            part: rt.signal(1),
            chosen: rt.signal(Value::Empty),
        }
    }

    pub fn chosen(self) -> Value {
        self.chosen.get()
    }

    pub fn clear(self) {
        self.choose(Value::Empty);
    }

    pub fn choose(self, row: Value) {
        self.chosen.set_if_changed(row);
    }
}

pub struct DataColumn<T> {
    title: String,
    width: Option<f32>,
    side: Side,
    badge: bool,
    value: Rc<dyn Fn(&T) -> Value>,
    format: &'static str,
}

#[derive(Clone, Copy)]
enum Side {
    Start,
    Center,
    End,
}

/// A column that shows a value of every row.
pub fn data_column<T, V: Into<Value>>(
    title: impl Into<String>,
    value: impl Fn(&T) -> V + 'static,
) -> DataColumn<T> {
    DataColumn {
        title: title.into(),
        width: None,
        side: Side::Start,
        badge: false,
        value: Rc::new(move |row| value(row).into()),
        format: "",
    }
}

impl<T> DataColumn<T> {
    /// How the value is written, such as `currency` or `date`.
    pub fn format(mut self, format: &'static str) -> Self {
        self.format = format;
        self
    }

    /// In points; without it the free space is shared.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn centered(mut self) -> Self {
        self.side = Side::Center;
        self
    }

    /// Against the end of the column, for numbers.
    pub fn at_end(mut self) -> Self {
        self.side = Side::End;
        self
    }

    pub fn as_badge(mut self) -> Self {
        self.badge = true;
        self
    }
}

/// Sorts the way a person expects: numbers by size, texts without their case.
struct SortKey(Value);

impl Ord for SortKey {
    fn cmp(&self, other: &Self) -> Ordering {
        sort_order(&self.0, &other.0)
    }
}
impl PartialOrd for SortKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for SortKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for SortKey {}

/// Whether a row is marked.
type Mark<T> = Box<dyn Fn(&T) -> bool>;

pub struct DataTable<T> {
    memory: TableMemory,
    rows: Vec<T>,
    columns: Vec<DataColumn<T>>,
    part: usize,
    empty: String,
    select: Option<Rc<dyn Fn(T)>>,
    open: Option<Rc<dyn Fn(T)>>,
    marked: Option<Mark<T>>,
}

/// A column for every field of the rows.
pub fn every_column(rows: &[Value]) -> Vec<DataColumn<Value>> {
    let names = match rows.first() {
        Some(Value::Record(fields)) => fields.keys().cloned().collect(),
        _ => Vec::new(),
    };
    let column = |name: String| data_column(name.clone(), move |row: &Value| row.field(&name));
    names.into_iter().map(column).collect()
}

/// A table of `rows`. It needs a height from the place it is in.
pub fn data_table<T: Clone + 'static>(
    memory: TableMemory,
    rows: Vec<T>,
    columns: Vec<DataColumn<T>>,
) -> DataTable<T> {
    DataTable {
        memory,
        rows,
        columns,
        part: 0,
        empty: String::new(),
        select: None,
        open: None,
        marked: None,
    }
}

impl<T: Clone + 'static> DataTable<T> {
    /// Shows this many rows at a time, with a pager below.
    pub fn in_parts_of(mut self, rows: usize) -> Self {
        self.part = rows;
        self
    }

    /// What stands in the table when there are no rows.
    pub fn empty(mut self, message: impl Into<String>) -> Self {
        self.empty = message.into();
        self
    }

    pub fn on_select(mut self, select: impl Fn(T) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }

    /// Which row is marked. The table follows when another one is selected
    /// somewhere else.
    pub fn marked(mut self, marked: impl Fn(&T) -> bool + 'static) -> Self {
        self.marked = Some(Box::new(marked));
        self
    }

    /// Runs after a double click, or Enter on the chosen row.
    pub fn on_open(mut self, open: impl Fn(T) + 'static) -> Self {
        self.open = Some(Rc::new(open));
        self
    }
}

impl<T: Clone + 'static> From<DataTable<T>> for View {
    fn from(data: DataTable<T>) -> View {
        let memory = data.memory;
        let mut rows = data.rows;
        // A click on a title sorts.
        let sort = memory.table.sort();
        if let Some((sort, column)) =
            sort.and_then(|sort| Some((sort, data.columns.get(sort.column)?)))
        {
            rows.sort_by_cached_key(|row| SortKey((column.value)(row)));
            if sort.direction == SortDirection::Descending {
                rows.reverse();
            }
        }
        let parts = match data.part {
            0 => 1,
            size => rows.len().div_ceil(size).max(1),
        };
        let part = memory.part.get().min(parts);
        let rows: Rc<Vec<T>> = Rc::new(match data.part {
            0 => rows,
            size => rows
                .into_iter()
                .skip((part - 1) * size)
                .take(size)
                .collect(),
        });
        if let Some(marked) = &data.marked {
            let at = rows.iter().position(marked);
            if memory.table.peek_selection().first() != at {
                match at {
                    Some(at) => memory.table.select_row(at),
                    None => memory.table.clear_selection(),
                }
            }
        }
        let heads = data.columns.iter().map(|column| {
            let head = match column.width {
                Some(width) => col(&column.title).fixed(width),
                None => col(&column.title),
            };
            let head = head.sortable(true);
            match column.side {
                Side::Start => head,
                Side::Center => head.center(),
                Side::End => head.trailing(),
            }
        });
        let heads = heads.collect();
        let (cells, columns) = (rows.clone(), data.columns);
        let empty = data.empty;
        let mut view = table(memory.table, heads, rows.len(), move |row, column| {
            let (row, column) = (&cells[row], &columns[column]);
            let shown = shown((column.value)(row), column.format);
            if column.badge && !shown.is_empty() {
                return badge(shown).into();
            }
            text(shown)
                .single_line()
                .text_color(ColorToken::Label)
                .into()
        })
        .empty(move || nothing_here(empty.clone()));
        if let Some(select) = data.select {
            let rows = rows.clone();
            view = view.single_selection().on_select(move |index| {
                if let Some(row) = index.and_then(|index| rows.get(index)) {
                    select(row.clone());
                }
            });
        } else {
            view = view.no_selection();
        }
        if let Some(open) = data.open {
            view = view.on_activate(move |index| {
                if let Some(row) = rows.get(index) {
                    open(row.clone());
                }
            });
        }
        if parts == 1 {
            return view.into();
        }
        div()
            .gap_2()
            .child(expanded(view))
            .child(pagination(part, parts).on_change(move |part| memory.part.set(part)))
            .into()
    }
}
