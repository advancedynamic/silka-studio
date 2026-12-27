//! Lists whose rows look the way the page wants.

use std::rc::Rc;

use silka::core::view::interactive;
use silka::prelude::*;

use super::controls::nothing_here;

/// The most rows that are drawn. All of them exist at once, because each can
/// have a different height.
const MOST: usize = 500;

/// Draws a row, from its place in the list and what is in it.
type Show<T> = Box<dyn Fn(usize, &T) -> View>;
/// Whether a row is marked.
type Mark<T> = Box<dyn Fn(&T) -> bool>;

pub struct DataList<T> {
    rows: Vec<T>,
    show: Show<T>,
    marked: Option<Mark<T>>,
    dividers: bool,
    empty: String,
    select: Option<Rc<dyn Fn(T)>>,
}

/// A list that scrolls. It needs a height from the place it is in.
pub fn data_list<T: Clone + 'static>(
    rows: Vec<T>,
    show: impl Fn(usize, &T) -> View + 'static,
) -> DataList<T> {
    DataList {
        rows,
        show: Box::new(show),
        marked: None,
        dividers: false,
        empty: String::new(),
        select: None,
    }
}

impl<T: Clone + 'static> DataList<T> {
    /// Which row is marked, for a list where one can be chosen.
    pub fn marked(mut self, marked: impl Fn(&T) -> bool + 'static) -> Self {
        self.marked = Some(Box::new(marked));
        self
    }

    /// Draws a line between the rows.
    pub fn dividers(mut self, dividers: bool) -> Self {
        self.dividers = dividers;
        self
    }

    /// What stands in the list when there are no rows.
    pub fn empty(mut self, message: impl Into<String>) -> Self {
        self.empty = message.into();
        self
    }

    pub fn on_select(mut self, select: impl Fn(T) + 'static) -> Self {
        self.select = Some(Rc::new(select));
        self
    }
}

impl<T: Clone + 'static> From<DataList<T>> for View {
    fn from(data: DataList<T>) -> View {
        if data.rows.is_empty() {
            return nothing_here(data.empty);
        }
        let hidden = data.rows.len().saturating_sub(MOST);
        let theme = active_theme();
        let mut rows = div();
        for (index, row) in data.rows.into_iter().take(MOST).enumerate() {
            if data.dividers && index > 0 {
                rows = rows.child(divider());
            }
            let look = div()
                .px(SpaceToken::S3)
                .py(SpaceToken::S2)
                .child((data.show)(index, &row));
            rows = match &data.select {
                None => rows.child(look),
                Some(select) => {
                    let select = select.clone();
                    let look = match data.marked.as_ref().is_some_and(|marked| marked(&row)) {
                        true => look.bg(ColorToken::Selection),
                        false => look,
                    };
                    rows.child(
                        interactive(look)
                            .label(format!("Row {}", index + 1))
                            .hover_background(theme.color.surface_hover)
                            .on_press(move || select(row.clone())),
                    )
                }
            };
        }
        if hidden > 0 {
            rows = rows.child(nothing_here(format!("{hidden} more rows are not shown.")));
        }
        scroll_view(rows).into()
    }
}
