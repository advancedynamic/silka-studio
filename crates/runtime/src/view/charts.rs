//! Charts and single numbers.

use std::rc::Rc;

use silka::chart::{ChartBuilder, NumberFormat};
use silka::core::view::item;
use silka::prelude::*;
use studio_model::{Scope, Value};

use super::data::{empty_box, noticed, Rows};
use super::look::{color, icon_named, label_text};
use super::{number_of, text_of, truthy};
use crate::parts::Part;
use crate::scope::Names;
use crate::session::{Place, Session};

/// How the numbers of a chart are written.
fn number_format(session: &Session, place: &Place, format: &str) -> NumberFormat {
    match format {
        "currency" => NumberFormat::Currency {
            symbol: Names::at(session, place).currency(),
            decimals: 0,
        },
        "percent" => NumberFormat::Percent(0),
        "integer" => NumberFormat::Fixed(0),
        _ => NumberFormat::Auto,
    }
}

fn amount(row: &Value, field: &str) -> Option<f64> {
    match row.at_path(field)? {
        Value::Number(number) => Some(*number),
        Value::Text(text) => text.trim().parse().ok().filter(|n: &f64| n.is_finite()),
        _ => None,
    }
}

pub(super) fn chart(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let Rows {
        all,
        loading,
        problem,
        source,
        notice,
        ..
    } = session.rows_of(part, place);
    let title = text_of(session, part, place, "title");
    if all.is_empty() && (loading || !problem.is_empty()) {
        return empty_box(session, &source, loading, &problem, "");
    }
    let category = text_of(session, part, place, "category");
    let format = text_of(session, part, place, "format");
    let mut rows: Vec<Value> = all.as_ref().clone();
    if truthy(session, part, place, "add_up") {
        let share = text_of(session, part, place, "value");
        let numbers: Vec<&str> = match part.kind.as_str() {
            "pie_chart" => vec![&share],
            _ => part.series.iter().map(|one| one.field.as_str()).collect(),
        };
        rows = studio_model::catalog::add_up(rows, &category, &numbers);
    }
    let name = {
        let category = category.clone();
        let session = session.clone();
        move |row: &Value| {
            let value = row.at_path(&category).cloned().unwrap_or_default();
            let text = value.to_text();
            // A day is easier to read the way people write it.
            if studio_model::formula::is_date(&text) {
                session.format(&value, "date")
            } else {
                text
            }
        }
    };
    let finish = |chart: ChartBuilder<Value>| -> View {
        let mut chart = chart
            .x_label(name.clone())
            .legend(truthy(session, part, place, "legend"))
            .value_format(number_format(session, place, &format))
            .empty("No data yet");
        if !title.is_empty() {
            chart = chart.title(title.clone());
        }
        // On the canvas a change of a setting is not an event to watch.
        if session.is_design() {
            chart = chart.animated(false);
        }
        noticed(chart.into(), &notice)
    };
    if part.kind == "pie_chart" {
        let field = text_of(session, part, place, "value");
        // Nothing to share out is nothing to draw.
        let mut rows = rows;
        rows.retain(|row| amount(row, &field).is_some_and(|amount| amount > 0.0));
        let slices = if truthy(session, part, place, "donut") {
            donut_chart(rows)
        } else {
            pie_chart(rows)
        };
        let named = if title.is_empty() {
            "Value".to_string()
        } else {
            title.clone()
        };
        finish(slices.y_named(named, move |row| {
            amount(row, &field).unwrap_or(0.0).max(0.0)
        }))
    } else {
        let mut chart = match part.kind.as_str() {
            "bar_chart" => {
                let bars = bar_chart(rows);
                if truthy(session, part, place, "stacked") {
                    bars.stacked()
                } else {
                    bars
                }
            }
            _ if truthy(session, part, place, "area") => area_chart(rows).category(),
            _ => line_chart(rows).category(),
        };
        for (index, series) in part.series.iter().enumerate() {
            let field = series.field.clone();
            let title = if series.title.is_empty() {
                series.field.clone()
            } else {
                series.title.clone()
            };
            chart = chart.y_opt(title, move |row| amount(row, &field));
            // One series has the color of the application; more need several.
            let usual = (part.series.len() == 1).then_some("accent");
            let ink = series.color.as_deref().or(usual);
            if let Some(ink) = ink.and_then(color) {
                chart = chart.color(index, ink);
            }
        }
        finish(chart)
    }
}

pub(super) fn gauge(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let t = active_theme();
    let min = number_of(session, part, place, "min").unwrap_or(0.0);
    let max = number_of(session, part, place, "max").unwrap_or(100.0);
    let max = if max > min { max } else { min + 1.0 };
    let value = number_of(session, part, place, "value").unwrap_or(min);
    let format = text_of(session, part, place, "format");
    let label = text_of(session, part, place, "label");
    let mut dial = gauge_chart(value.clamp(min, max))
        .range(min, max)
        .value_format(number_format(session, place, &format));
    if session.is_design() {
        dial = dial.animated(false);
    }
    let dial = View::from(dial);
    let dial = match part.layout.height {
        studio_model::Size::Hug => {
            constrained(BoxConstraints::new(0.0, f32::INFINITY, 130.0, 130.0), dial).into()
        }
        _ => View::from(item(dial).grow(1.0).basis(0.0)),
    };
    if label.is_empty() {
        return column([dial]).cross(CrossAlign::Stretch).into();
    }
    column([
        row([label_text(
            &label,
            FontToken::Subheadline,
            ColorToken::SecondaryLabel,
        )])
        .main(MainAlign::Center)
        .into(),
        dial,
    ])
    .cross(CrossAlign::Stretch)
    .spacing(t.space(1.0))
    .into()
}

pub(super) fn stat_view(session: &Session, part: &Rc<Part>, place: &Place) -> View {
    let value = session.prop(part, place, "value");
    let format = text_of(session, part, place, "format");
    let shown = session.format(&value, &format);
    let shown = if shown.is_empty() {
        "–".into()
    } else {
        shown
    };
    let mut tile = stat(text_of(session, part, place, "label"), shown);
    let change = text_of(session, part, place, "change");
    if !change.is_empty() {
        tile = match text_of(session, part, place, "trend").as_str() {
            "up" => tile.change(Trend::Up, change),
            "down" => tile.change(Trend::Down, change),
            _ => tile.caption(change),
        };
    }
    if let Some(symbol) = icon_named(&text_of(session, part, place, "icon")) {
        tile = tile.icon(symbol);
    }
    tile.into()
}
