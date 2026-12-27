//! The components that can be put on a page.

use silka::core::input::{KeyCode, NamedKey};
use silka::core::view::{pad, tagged};
use silka::prelude::*;
use studio_model::catalog::{catalog, ComponentSpec, Group};

use crate::area::area;
use crate::icons::kind_icon;
use crate::kit::*;
use crate::studio::{Carried, Studio};

/// Whether a component is what someone searching for `query` means. All words
/// have to be somewhere in its name, group or description.
fn matches(spec: &ComponentSpec, query: &str) -> bool {
    let text = format!(
        "{} {} {} {}",
        spec.title,
        spec.kind,
        spec.group.title(),
        spec.summary
    )
    .to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

pub fn found(query: &str) -> Vec<&'static ComponentSpec> {
    let mut found: Vec<_> = catalog()
        .iter()
        .filter(|spec| !spec.hidden && matches(spec, query))
        .collect();
    // Those with the word in their name before those that only mention it.
    let query = query.trim().to_lowercase();
    if !query.is_empty() {
        found.sort_by_key(|spec| !spec.title.to_lowercase().contains(&query));
    }
    found
}

pub fn palette(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let query = studio.search.get();
    let (search, first, down) = (studio.clone(), studio.clone(), studio.clone());
    let field = input(&query, "Search components")
        .key("search")
        .placeholder("Search")
        .leading(
            small_icon(IconName::Search)
                .size_raw(12.0)
                .color_raw(pale_ink(&active_theme())),
        )
        .arrow_keys(silka::widgets::text_field::ArrowKeys::Bubble)
        .on_change(move |text| search.search.set(text.to_string()))
        .on_submit(move |text| {
            if let Some(spec) = found(text).first().filter(|_| !text.trim().is_empty()) {
                first.insert_kind(spec.kind);
            }
        });
    let field = area("", tagged("search", field))
        .role(silka::core::access::AccessRole::Container)
        .focusable(false)
        .quiet()
        .on_key(move |k| {
            let down_key = matches!(k.code, KeyCode::Named(NamedKey::ArrowDown));
            if down_key {
                down.focus_on("components");
            }
            down_key
        });

    // A part that only goes into one other component is a riddle without it.
    let usable = studio
        .read_page(|_, page| {
            let mut kinds = Vec::new();
            page.root.walk(&mut |node| kinds.push(node.kind.clone()));
            kinds
        })
        .unwrap_or_default();
    let mut specs = found(&query);
    specs.retain(|spec| {
        spec.parents
            .is_none_or(|parents| parents.iter().any(|p| usable.iter().any(|k| k == p)))
    });
    let mut rows: Vec<View> = Vec::new();
    if query.trim().is_empty() {
        for group in Group::ALL {
            let of: Vec<_> = specs.iter().filter(|s| s.group == group).collect();
            if of.is_empty() {
                continue;
            }
            rows.push(
                pad(
                    edges(8.0, EDGE, 3.0, EDGE),
                    small(group.title()).font_semibold(),
                )
                .into(),
            );
            rows.extend(of.into_iter().map(|spec| entry(&studio, spec)));
        }
    } else {
        rows.extend(specs.iter().map(|spec| entry(&studio, spec)));
        if specs.is_empty() {
            rows.push(nothing(
                "Nothing found",
                "Try another word, such as “text” or “list”.",
            ));
        }
    }
    stretched([
        pad(edges(8.0, EDGE, 4.0, EDGE), field).into(),
        expanded(
            scroll_view(tagged(
                "components",
                pad(edges(0.0, 0.0, 12.0, 0.0), stretched(rows)),
            ))
            .focusable(false),
        )
        .into(),
    ])
}

/// One component: dragged to its place, or added with a double click, with
/// Enter, or with the plus that appears under the pointer.
fn entry(studio: &Studio, spec: &'static ComponentSpec) -> View {
    let studio = studio.clone();
    component(spec.kind, move |_| {
        let over = use_signal(|| false);
        let (add, help, plus) = (studio.clone(), studio.clone(), studio.clone());
        let t = active_theme();
        let button: View = if over.get() {
            area(
                format!("Add {}", spec.title),
                sized(
                    20.0,
                    ROW - 4.0,
                    center(
                        small_icon(IconName::Plus)
                            .size_raw(12.0)
                            .color(ColorToken::Accent),
                    ),
                ),
            )
            .focusable(false)
            .on_press(move |_| plus.insert_kind(spec.kind))
            .into()
        } else {
            gap(20.0, 0.0)
        };
        let inside = row([
            sized(
                24.0,
                ROW,
                align_start(kind_icon(spec.kind).color_raw(soft_ink(&t))),
            ),
            View::from(expanded(body(spec.title))),
            button,
        ])
        .cross(CrossAlign::Center)
        .padding(edges(0.0, 4.0, 0.0, 8.0));
        // The colour under the pointer; the drag source around it does the
        // rest.
        let shown = area("", high(ROW, inside))
            .role(silka::core::access::AccessRole::Container)
            .focusable(false)
            .on_hover(move |on| {
                over.set_if_changed(on);
                help.help
                    .set(on.then(|| (spec.title.to_string(), spec.summary.to_string())));
            });
        let source = drag_source(
            &studio.drag,
            DragItem::new(Carried::New(spec.kind)).label(spec.title),
            shown,
        )
        .on_activate(move || add.insert_kind(spec.kind));
        pad(edges(0.0, 4.0, 0.0, 4.0), source).into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_finds_names_first_and_never_hidden_components() {
        assert_eq!(found("butt")[0].kind, "button");
        assert!(found("page").iter().all(|s| s.kind != "page"));
        assert!(found("zzz").is_empty());
    }
}
