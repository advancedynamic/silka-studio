//! The settings of a web service and its requests, with a way to try them.

use std::collections::BTreeMap;
use std::rc::Rc;

use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::item;
use silka::widgets::ToastTone;
use studio_model::document::{Value, VariableKind};
use studio_model::formula::parse_template;
use studio_model::{
    import, BodyKind, DataSource, Header, HeaderValue, Method, Operation, Pagination, Purpose,
    QueryItem, RestSource, SourceKind,
};

use super::answer::{as_text, hint, lines, rows_at, tree};
use super::editor::{kept, part};
use super::grid::table_of;
use super::needs::{inputs_of, typed_value};
use super::secrets::{names_of, origin_of, secret_fields, Wanted};
use super::sheet::fields_of;
use super::trial::Outcome;
use super::Look;
use crate::kit::*;
use crate::studio::Studio;

/// Rows of an answer that become example rows.
const EXAMPLES: usize = 10;

const PURPOSES: [(Purpose, &str); 5] = [
    (Purpose::List, "Gives the rows"),
    (Purpose::Create, "Adds a row"),
    (Purpose::Update, "Changes a row"),
    (Purpose::Delete, "Deletes a row"),
    (Purpose::Other, "Something else"),
];

const METHODS: [Method; 5] = [
    Method::Get,
    Method::Post,
    Method::Put,
    Method::Patch,
    Method::Delete,
];

impl Studio {
    fn change_rest(
        &self,
        name: &str,
        field: Option<&str>,
        change: impl FnOnce(&mut RestSource),
    ) -> Result<(), String> {
        self.change_source(name, field, |source| {
            if let SourceKind::Rest(rest) = &mut source.kind {
                change(rest);
            }
        })
    }
}

/// Changes one request of a service.
#[derive(Clone)]
struct Request {
    studio: Studio,
    source: String,
    index: usize,
}

impl Request {
    fn field(&self, what: &str) -> String {
        format!("request:{}:{}:{what}", self.source, self.index)
    }

    fn typing(&self, what: &str, change: impl FnOnce(&mut Operation)) -> Result<(), String> {
        let (at, field) = (self.index, self.field(what));
        self.studio.change_rest(&self.source, Some(&field), |rest| {
            if let Some(operation) = rest.operations.get_mut(at) {
                change(operation);
            }
        })
    }

    fn now(&self, change: impl FnOnce(&mut Operation)) {
        let at = self.index;
        let done = self.studio.change_rest(&self.source, None, |rest| {
            if let Some(operation) = rest.operations.get_mut(at) {
                change(operation);
            }
        });
        self.studio.tell(done);
    }

    /// A field for one line of text.
    fn text(
        &self,
        what: &str,
        label: &str,
        saved: &str,
        hint: &str,
        set: impl Fn(&mut Operation, String) + 'static,
    ) -> View {
        let (own, key) = (self.clone(), what.to_string());
        bound_input(
            &self.studio,
            &self.field(what),
            label,
            saved.into(),
            hint,
            move |text| own.typing(&key, |op| set(op, text.to_string())),
        )
    }

    /// A field for something that may have formulas in it.
    fn value(
        &self,
        what: &str,
        label: &str,
        saved: &Value,
        hint: &str,
        set: impl Fn(&mut Operation, Value) + 'static,
    ) -> View {
        let (own, key) = (self.clone(), what.to_string());
        bound_input(
            &self.studio,
            &self.field(what),
            label,
            shown_value(saved),
            hint,
            move |text| {
                let value = read_value(text)?;
                own.typing(&key, |op| set(op, value))
            },
        )
    }
}

/// Lists and records inside a request are written as they are in the project
/// file, everything else as it is typed everywhere.
fn shown_value(value: &Value) -> String {
    match value {
        Value::List(_) | Value::Record(_) => serde_json::to_string(value).unwrap_or_default(),
        other => other.to_typed(),
    }
}

fn read_value(text: &str) -> Result<Value, String> {
    let plain = text.trim();
    if plain.starts_with('[') || plain.starts_with("{\"") || plain == "{}" {
        return serde_json::from_str(plain)
            .map_err(|_| "Something is missing here. A list looks like [1, 2].".into());
    }
    if let Some(formula) = plain.strip_prefix('=') {
        studio_model::formula::parse(formula).map_err(|error| error.message)?;
    } else {
        parse_template(text).map_err(|error| error.message)?;
    }
    Ok(Value::from_typed(text))
}

/// The address, the headers and the secrets.
pub(crate) fn settings(studio: &Studio, source: &DataSource, rest: &RestSource) -> View {
    let name = source.name.clone();
    let address = {
        let (s, own) = (studio.clone(), name.clone());
        bound_input(
            studio,
            "service address",
            "Address of the service",
            rest.base_url.clone(),
            "https://api.example.com/v1",
            move |text| {
                let text = text.trim().to_string();
                let known = text.is_empty() || studio_model::origin(&text).is_some();
                s.change_rest(&own, Some("service address"), |rest| rest.base_url = text)?;
                if known {
                    Ok(())
                } else {
                    Err("An address starts with https:// and has the name of a computer.".into())
                }
            },
        )
    };
    let mut headers: Vec<View> = Vec::new();
    for (i, header) in rest.headers.iter().enumerate() {
        headers.push(header_line(studio, &name, i, header));
    }
    let (s, own) = (studio.clone(), name.clone());
    let (k, own2) = (studio.clone(), name.clone());
    headers.push(
        row([
            View::from(push("Add a header", true).on_press(move |_| {
                let done = s.change_rest(&own, None, |rest| {
                    rest.headers.push(Header::new("", HeaderValue::text("")));
                });
                s.tell(done);
            })),
            push("Add a key or token", true)
                .on_press(move |_| {
                    let done = k.change_rest(&own2, None, |rest| {
                        rest.headers.push(Header::new(
                            "Authorization",
                            HeaderValue::secret("API key", "Bearer "),
                        ));
                    });
                    k.tell(done);
                })
                .into(),
        ])
        .spacing(6.0)
        .into(),
    );
    let mut parts = vec![
        part(
            "Address",
            "What all requests of this service begin with.",
            vec![address],
        ),
        part(
            "Sent with every request",
            "A key or a token is only a name here. Each person who uses the application enters \
             their own, and it stays in the keychain of their computer.",
            headers,
        ),
    ];
    let names = names_of(source, None);
    if let (false, Some(address)) = (names.is_empty(), origin_of(source)) {
        parts.push(part(
            "Keys for trying",
            "Needed when you press “Try it”. They are kept in the keychain of this computer and \
             never in the project.",
            secret_fields(
                studio,
                names.iter().map(|n| Wanted::secret(&address, n)).collect(),
            ),
        ));
    }
    stretched(parts)
}

fn header_line(studio: &Studio, source: &str, i: usize, header: &Header) -> View {
    let change = |what: &'static str, set: fn(&mut Header, &str)| {
        let (s, own) = (studio.clone(), source.to_string());
        let field = format!("header {i} {what}");
        move |text: &str| s.change_rest(&own, Some(&field), |rest| set(&mut rest.headers[i], text))
    };
    let name = bound_input(
        studio,
        &format!("header {i} name"),
        &format!("Name of header {}", i + 1),
        header.name.clone(),
        "Accept-Language",
        change("name", |header, text| header.name = text.trim().into()),
    );
    let (s, own) = (studio.clone(), source.to_string());
    let is_secret = matches!(header.value, HeaderValue::Secret { .. });
    let kind = choices(
        &format!("What header {} is", i + 1),
        &[(false, "Text"), (true, "Secret")],
        is_secret,
        move |secret| {
            let done = s.change_rest(&own, None, |rest| {
                rest.headers[i].value = if secret {
                    HeaderValue::secret("API key", "")
                } else {
                    HeaderValue::text("")
                };
            });
            s.tell(done);
        },
    );
    let mut parts = vec![kept(180.0, name), kept(130.0, kind)];
    match &header.value {
        HeaderValue::Text(text) => parts.push(
            expanded(bound_input(
                studio,
                &format!("header {i} value"),
                &format!("Value of header {}", i + 1),
                text.clone(),
                "Text, may have {formulas}",
                change("value", |header, text| {
                    header.value = HeaderValue::text(text)
                }),
            ))
            .into(),
        ),
        HeaderValue::Secret { secret, prefix, .. } => {
            parts.push(kept(
                110.0,
                bound_input(
                    studio,
                    &format!("header {i} prefix"),
                    &format!("Before the secret of header {}", i + 1),
                    prefix.clone(),
                    "Before it",
                    change("prefix", |header, text| {
                        if let HeaderValue::Secret { prefix, .. } = &mut header.value {
                            *prefix = text.into();
                        }
                    }),
                ),
            ));
            parts.push(
                expanded(bound_input(
                    studio,
                    &format!("header {i} secret"),
                    &format!("What the secret of header {} is called", i + 1),
                    secret.clone(),
                    "What it is called, not the key itself",
                    change("secret", |header, text| {
                        if let HeaderValue::Secret { secret, .. } = &mut header.value {
                            *secret = text.trim().into();
                        }
                    }),
                ))
                .into(),
            );
        }
    }
    let (s, own) = (studio.clone(), source.to_string());
    parts.push(
        icon_tool(
            small_icon(IconName::Minus).size_raw(12.0),
            &format!("Remove header {}", i + 1),
            true,
        )
        .on_press(move |_| {
            let done = s.change_rest(&own, None, |rest| {
                rest.headers.remove(i);
            });
            s.tell(done);
        })
        .into(),
    );
    row(parts).spacing(8.0).cross(CrossAlign::Start).into()
}

/// The requests: one is chosen, changed and tried.
pub(crate) fn requests(
    cx: &BuildCtx,
    studio: &Studio,
    source: &DataSource,
    rest: &RestSource,
) -> View {
    let name = source.name.clone();
    let count = rest.operations.len();
    let index = studio.data.request.get().min(count.saturating_sub(1));
    let choose = {
        let (s, names) = (
            studio.clone(),
            rest.operations
                .iter()
                .map(|op| op.name.clone())
                .collect::<Vec<_>>(),
        );
        let now = rest.operations.get(index);
        let shown = now.map_or_else(
            || faint("No request yet").size(13.0),
            |op| body(format!("{} · {}", op.name, op.method.as_str())),
        );
        popup_button(
            studio,
            "Request",
            shown,
            now.map_or("", |op| op.name.as_str()),
            move || {
                let names = names.iter().enumerate();
                names
                    .map(|(i, name)| item(i.to_string(), name).into())
                    .collect()
            },
            move |id: &str| {
                s.finish_typing();
                s.data.request.set(id.parse().unwrap_or_default());
                s.data.trials.stop();
                s.data.inputs.set(BTreeMap::new());
            },
        )
    };
    let add = {
        let (s, own) = (studio.clone(), name.clone());
        popup_button(
            studio,
            "Add a request",
            body("Add"),
            "",
            || {
                PURPOSES
                    .iter()
                    .map(|(_, title)| item(*title, *title).into())
                    .collect()
            },
            move |title: &str| {
                let found = PURPOSES.iter().find(|(_, t)| *t == title);
                let purpose = found.map_or(Purpose::Other, |(p, _)| *p);
                let mut at = 0;
                let done = s.change_rest(&own, None, |rest| {
                    rest.operations.push(new_request(rest, purpose));
                    at = rest.operations.len() - 1;
                });
                s.tell(done);
                s.data.request.set(at);
                s.data.trials.stop();
            },
        )
    };
    let remove = {
        let (s, own) = (studio.clone(), name.clone());
        push("Remove", count > 0).on_press(move |_| {
            let done = s.change_rest(&own, None, |rest| {
                rest.operations.remove(index);
            });
            s.tell(done);
            s.data.trials.stop();
        })
    };
    let bar = pad(
        edges(0.0, 0.0, 10.0, 0.0),
        row([kept(300.0, choose), kept(70.0, add), remove.into()])
            .spacing(6.0)
            .cross(CrossAlign::Center),
    );
    let Some(operation) = rest.operations.get(index) else {
        return stretched([
            bar.into(),
            nothing(
                "No request yet",
                "Add the one that gives the rows. Its answer shows which fields there are.",
            ),
        ]);
    };
    let at = Request {
        studio: studio.clone(),
        source: name,
        index,
    };
    stretched([
        bar.into(),
        request_form(&at, operation),
        try_part(cx, &at, source, operation),
    ])
}

fn new_request(rest: &RestSource, purpose: Purpose) -> Operation {
    let list = rest.operation_for(Purpose::List);
    let path = list.map_or("/", |op| op.path.as_str());
    let one = format!("{}/{{input.id}}", path.trim_end_matches('/'));
    let (name, method, path) = match purpose {
        Purpose::List => ("List", Method::Get, path.to_string()),
        Purpose::Create => ("Add", Method::Post, path.to_string()),
        Purpose::Update => ("Change", Method::Put, one),
        Purpose::Delete => ("Delete", Method::Delete, one),
        Purpose::Other => ("Request", Method::Post, "/".to_string()),
    };
    let name = std::iter::once(name.to_string())
        .chain((2..).map(|n| format!("{name} {n}")))
        .find(|name| rest.operation(name).is_none())
        .unwrap_or_default();
    Operation::new(name, purpose, method, path)
}

fn request_form(at: &Request, operation: &Operation) -> View {
    let studio = &at.studio;
    let name = {
        let (own, all) = (at.clone(), at.clone());
        bound_input(
            studio,
            &at.field("name"),
            "Name of the request",
            operation.name.clone(),
            "",
            move |text| {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return Err("The request needs a name.".into());
                }
                let taken = all.studio.peek(|p| {
                    let SourceKind::Rest(rest) = &p.source(&all.source)?.kind else {
                        return None;
                    };
                    let mut others = rest.operations.iter().enumerate();
                    Some(others.any(|(i, op)| i != all.index && op.name == text))
                });
                if taken.flatten() == Some(true) {
                    return Err("Another request has this name.".into());
                }
                own.typing("name", |op| op.name = text)
            },
        )
    };
    let purpose = {
        let own = at.clone();
        let title = PURPOSES
            .iter()
            .find(|(p, _)| *p == operation.purpose)
            .map_or("", |(_, t)| *t);
        popup_button(
            studio,
            "What the request does",
            body(title),
            title,
            || {
                PURPOSES
                    .iter()
                    .map(|(_, title)| item(*title, *title).into())
                    .collect()
            },
            move |title: &str| {
                if let Some((purpose, _)) = PURPOSES.iter().find(|(_, t)| *t == title) {
                    own.now(|op| op.purpose = *purpose);
                }
            },
        )
    };
    let method = {
        let own = at.clone();
        popup_button(
            studio,
            "Method",
            body(operation.method.as_str()),
            operation.method.as_str(),
            || {
                METHODS
                    .iter()
                    .map(|m| item(m.as_str(), m.as_str()).into())
                    .collect()
            },
            move |id: &str| {
                if let Some(method) = METHODS.into_iter().find(|m| m.as_str() == id) {
                    own.now(|op| op.method = method);
                }
            },
        )
    };
    let path = {
        let own = at.clone();
        bound_input(
            studio,
            &at.field("path"),
            "Path",
            operation.path.clone(),
            "/customers/{input.id}",
            move |text| {
                parse_template(text).map_err(|error| error.message)?;
                own.typing("path", |op| op.path = text.trim().into())
            },
        )
    };
    let mut request = vec![
        named("Name", kept(320.0, name)),
        named("What it does", kept(200.0, purpose)),
        named(
            "Address",
            row([kept(96.0, method), expanded(path).into()])
                .spacing(6.0)
                .cross(CrossAlign::Start),
        ),
    ];
    let mut query: Vec<View> = Vec::new();
    for (i, one) in operation.query.iter().enumerate() {
        query.push(query_line(at, i, one));
    }
    let own = at.clone();
    query.push(
        row([View::from(push("Add to the address", true).on_press(
            move |_| {
                own.now(|op| op.query.push(QueryItem::new("", Value::text(""))));
            },
        ))])
        .into(),
    );
    request.push(named(
        "After the ?",
        column(query).spacing(5.0).cross(CrossAlign::Stretch),
    ));
    if operation.method != Method::Get {
        request.extend(body_rows(at, operation));
    }
    let mut parts = vec![part(
        "Request",
        "What the action passes in is called input, for example {input.id} for the number of a row.",
        request,
    )];
    let mut answer = vec![named(
        "Where the rows are",
        kept(
            320.0,
            at.text(
                "rows",
                "Where the rows are",
                &operation.rows_path,
                "The whole answer is the list",
                |op, text| op.rows_path = text.trim().into(),
            ),
        ),
    )];
    if operation.purpose == Purpose::List {
        answer.extend(paging_rows(at, &operation.pagination));
    }
    parts.push(part(
        "Answer",
        "Try the request, then click the list in the answer. That fills this in.",
        answer,
    ));
    stretched(parts)
}

fn query_line(at: &Request, i: usize, one: &QueryItem) -> View {
    let own = at.clone();
    let name = at.text(
        &format!("query {i} name"),
        &format!("Name of value {}", i + 1),
        &one.name,
        "search",
        move |op, text| op.query[i].name = text.trim().into(),
    );
    let kind = choices(
        &format!("What value {} is", i + 1),
        &[(false, "Text"), (true, "Secret")],
        one.secret.is_some(),
        move |secret| {
            own.now(|op| {
                op.query[i].secret = secret.then(|| "API key".to_string());
                op.query[i].value = Value::Empty;
            });
        },
    );
    let value = match &one.secret {
        Some(secret) => at.text(
            &format!("query {i} secret"),
            &format!("What the secret of value {} is called", i + 1),
            secret,
            "What it is called, not the key itself",
            move |op, text| op.query[i].secret = Some(text.trim().into()),
        ),
        None => at.value(
            &format!("query {i} value"),
            &format!("Value {}", i + 1),
            &one.value,
            "Text or a formula such as =search",
            move |op, value| op.query[i].value = value,
        ),
    };
    let own = at.clone();
    let remove = icon_tool(
        small_icon(IconName::Minus).size_raw(12.0),
        &format!("Remove value {}", i + 1),
        true,
    )
    .on_press(move |_| {
        own.now(|op| {
            op.query.remove(i);
        });
    });
    row([
        kept(150.0, name),
        kept(130.0, kind),
        expanded(value).into(),
        remove.into(),
    ])
    .spacing(6.0)
    .cross(CrossAlign::Start)
    .into()
}

#[derive(Clone, Copy, PartialEq)]
enum Sent {
    Usual,
    Fields,
    Value,
}

fn body_rows(at: &Request, operation: &Operation) -> Vec<View> {
    let own = at.clone();
    let now = match &operation.body {
        Value::Empty => Sent::Usual,
        Value::Record(_) => Sent::Fields,
        _ => Sent::Value,
    };
    let usual = match operation.purpose {
        Purpose::Create | Purpose::Update => "The whole record",
        _ => "Nothing",
    };
    let known = at
        .studio
        .peek(|p| p.source(&at.source).map(DataSource::known_fields))
        .flatten()
        .unwrap_or_default();
    let what = choices(
        "What is sent",
        &[
            (Sent::Usual, usual),
            (Sent::Fields, "These fields"),
            (Sent::Value, "A value"),
        ],
        now,
        move |sent| {
            if sent == now {
                return;
            }
            own.now(|op| {
                op.body = match sent {
                    Sent::Usual => Value::Empty,
                    Sent::Value => Value::formula("input"),
                    // Those of the record are what is wanted most often.
                    Sent::Fields => Value::Record(
                        known
                            .iter()
                            .map(|f| {
                                let path = studio_model::formula::field_path("input", f);
                                (f.clone(), Value::formula(path))
                            })
                            .collect(),
                    ),
                };
            });
        },
    );
    let mut rows = vec![named("What is sent", kept(360.0, what))];
    match &operation.body {
        Value::Record(fields) => {
            let mut parts: Vec<View> = Vec::new();
            for (name, value) in fields {
                parts.push(body_line(at, operation, name, value));
            }
            parts.push(new_body_field(at, fields));
            rows.push(named(
                "Fields",
                column(parts).spacing(5.0).cross(CrossAlign::Stretch),
            ));
        }
        Value::Empty => {}
        value => rows.push(named(
            "Value",
            at.value(
                "body",
                "The value that is sent",
                value,
                "=input",
                |op, value| {
                    op.body = value;
                },
            ),
        )),
    }
    if operation.sent_body() != Value::Empty {
        let own = at.clone();
        let kinds: Vec<(BodyKind, &str)> =
            BodyKind::ALL.into_iter().map(|k| (k, k.title())).collect();
        rows.push(named(
            "Written as",
            kept(
                420.0,
                choices("Written as", &kinds, operation.body_kind, move |kind| {
                    own.now(|op| op.body_kind = kind);
                }),
            ),
        ));
    }
    rows
}

/// Adds a field that is sent. They are in the order of their names, so a name
/// is typed first and has its place afterwards.
fn new_body_field(at: &Request, fields: &studio_model::Record) -> View {
    let state = at.studio.data.new_field;
    let typed = state.get();
    let name = typed.trim().to_string();
    let is_new = !name.is_empty() && !fields.contains_key(&name);
    let add = {
        let own = at.clone();
        Rc::new(move || {
            if !is_new {
                return;
            }
            own.now(|op| {
                if let Value::Record(fields) = &mut op.body {
                    fields.insert(name.clone(), Value::text(""));
                }
            });
            state.set(String::new());
        })
    };
    let enter = add.clone();
    row([
        kept(
            180.0,
            input(typed, "Name of a new field to send")
                .key("new sent field")
                .placeholder("Name")
                .on_change(move |text| state.set(text.to_string()))
                .on_submit(move |_| enter()),
        ),
        push("Add a field to send", is_new)
            .on_press(move |_| add())
            .into(),
    ])
    .spacing(6.0)
    .into()
}

fn body_line(at: &Request, operation: &Operation, name: &str, value: &Value) -> View {
    let old = name.to_string();
    let field = {
        let old = old.clone();
        at.value(
            &format!("body {name} value"),
            &format!("What {name} is"),
            value,
            "Text or a formula such as =input.name",
            move |op, value| {
                if let Value::Record(fields) = &mut op.body {
                    fields.insert(old.clone(), value);
                }
            },
        )
    };
    let title = pad(edges(4.0, 0.0, 0.0, 0.0), body(name).size(12.0));
    let mut parts = vec![kept(180.0, title), expanded(field).into()];
    if operation.body_kind == BodyKind::Multipart {
        let (own, field) = (at.clone(), old.clone());
        let is_file = operation.files.contains(&old);
        parts.push(kept(
            110.0,
            choices(
                &format!("What {name} holds"),
                &[(false, "Text"), (true, "File")],
                is_file,
                move |file| {
                    own.now(|op| {
                        op.files.retain(|f| *f != field);
                        if file {
                            op.files.push(field.clone());
                        }
                    });
                },
            ),
        ));
    }
    let own = at.clone();
    parts.push(
        icon_tool(
            small_icon(IconName::Minus).size_raw(12.0),
            &format!("Do not send {name}"),
            true,
        )
        .on_press(move |_| {
            own.now(|op| {
                if let Value::Record(fields) = &mut op.body {
                    fields.remove(&old);
                }
                op.files.retain(|f| *f != old);
            });
        })
        .into(),
    );
    row(parts).spacing(6.0).cross(CrossAlign::Start).into()
}

#[derive(Clone, Copy, PartialEq)]
enum Paging {
    None,
    Page,
    Offset,
    Cursor,
}

fn paging_rows(at: &Request, paging: &Pagination) -> Vec<View> {
    let now = match paging {
        Pagination::None => Paging::None,
        Pagination::Page { .. } => Paging::Page,
        Pagination::Offset { .. } => Paging::Offset,
        Pagination::Cursor { .. } => Paging::Cursor,
    };
    let own = at.clone();
    let kind = choices(
        "How a long list comes",
        &[
            (Paging::None, "At once"),
            (Paging::Page, "By page"),
            (Paging::Offset, "By row"),
            (Paging::Cursor, "By marker"),
        ],
        now,
        move |to| {
            if to == now {
                return;
            }
            own.now(|op| {
                op.pagination = match to {
                    Paging::None => Pagination::None,
                    Paging::Page => Pagination::page("page", "per_page", 50),
                    Paging::Offset => Pagination::offset("offset", "limit", 50),
                    Paging::Cursor => Pagination::cursor("cursor", "next_cursor"),
                };
            });
        },
    );
    let count = |what: &'static str, label: &str, saved: u32, least: u32| {
        let own = at.clone();
        kept(
            90.0,
            bound_input(
                &at.studio,
                &at.field(what),
                label,
                saved.to_string(),
                "",
                move |text| {
                    let number = text.trim().parse::<u32>().ok().filter(|n| *n >= least);
                    let number = number.ok_or(if least == 0 {
                        "Type a whole number, 0 or more."
                    } else {
                        "Type a whole number, 1 or more."
                    })?;
                    own.typing(what, |op| match &mut op.pagination {
                        Pagination::Page { first, .. } if what == "first" => *first = number,
                        Pagination::Page { size, .. } => *size = number,
                        Pagination::Offset { limit, .. } => *limit = number,
                        _ => {}
                    })
                },
            ),
        )
    };
    let name = |what: &'static str, label: &str, saved: &str| {
        kept(
            200.0,
            at.text(what, label, saved, "", move |op, text| {
                let text = text.trim().to_string();
                match (&mut op.pagination, what) {
                    (Pagination::Page { page_param, .. }, "place") => *page_param = text,
                    (Pagination::Page { size_param, .. }, _) => *size_param = text,
                    (Pagination::Offset { offset_param, .. }, "place") => *offset_param = text,
                    (Pagination::Offset { limit_param, .. }, _) => *limit_param = text,
                    (Pagination::Cursor { cursor_param, .. }, "place") => *cursor_param = text,
                    (Pagination::Cursor { next_path, .. }, _) => *next_path = text,
                    _ => {}
                }
            }),
        )
    };
    let mut rows = vec![named("A long list comes", kept(360.0, kind))];
    match paging {
        Pagination::None => {}
        Pagination::Page {
            page_param,
            size_param,
            size,
            first,
            ..
        } => {
            rows.push(named(
                "Page is called",
                name("place", "Page is called", page_param),
            ));
            rows.push(named("First page", count("first", "First page", *first, 0)));
            rows.push(named(
                "Size is called",
                name("size name", "Size is called", size_param),
            ));
            rows.push(named(
                "Rows at a time",
                count("size", "Rows at a time", *size, 1),
            ));
        }
        Pagination::Offset {
            offset_param,
            limit_param,
            limit,
            ..
        } => {
            rows.push(named(
                "Start is called",
                name("place", "Start is called", offset_param),
            ));
            rows.push(named(
                "Size is called",
                name("size name", "Size is called", limit_param),
            ));
            rows.push(named(
                "Rows at a time",
                count("size", "Rows at a time", *limit, 1),
            ));
        }
        Pagination::Cursor {
            cursor_param,
            next_path,
            ..
        } => {
            rows.push(named(
                "Marker is called",
                name("place", "Marker is called", cursor_param),
            ));
            rows.push(named(
                "Next marker is at",
                name("size name", "Next marker is at", next_path),
            ));
        }
    }
    rows
}

/// Whether what is typed for an input should not be seen.
fn is_private(name: &str) -> bool {
    let name = name.to_lowercase();
    ["password", "secret", "token", "pin"]
        .iter()
        .any(|word| name.contains(word))
}

/// The fields for what an action would pass in, the button, and the outcome.
pub(super) fn try_it(
    studio: &Studio,
    source: &DataSource,
    operation: &Operation,
) -> (Vec<View>, Option<Outcome>) {
    let state = studio.data.inputs;
    let typed = state.get();
    let names = inputs_of(source, &operation.name);
    let mut rows: Vec<View> = names
        .iter()
        .map(|name| {
            let shown = typed.get(name).cloned().unwrap_or_default();
            let key = name.clone();
            named(
                name,
                kept(
                    320.0,
                    input(shown, &format!("Try with {name}"))
                        .key(format!("try {name}"))
                        .masked(is_private(name))
                        .on_change(move |text| {
                            let text = text.to_string();
                            state.update(|typed| {
                                typed.insert(key.clone(), text);
                            });
                        }),
                ),
            )
        })
        .collect();
    let outcome = studio.data.trials.outcome(&source.name, &operation.name);
    let busy = outcome == Some(Outcome::Waiting);
    let (s, own, op) = (studio.clone(), source.clone(), operation.clone());
    let press = push(if busy { "Asking…" } else { "Try it" }, !busy).on_press(move |_| {
        s.finish_typing();
        let typed = state.peek();
        let mut input = BTreeMap::new();
        for name in &names {
            let text = typed.get(name).cloned().unwrap_or_default();
            if text.is_empty() {
                continue;
            }
            let field = own.fields.iter().find(|f| f.name == *name);
            let kind = field.map_or(VariableKind::Text, |f| f.kind);
            // It is only words here: a formula has nothing to work with.
            let value = if text.starts_with('=') {
                Value::text(text)
            } else {
                match typed_value(kind, &text) {
                    Ok(value) => value,
                    Err(why) => {
                        s.say(ToastTone::Warning, format!("{name}: {why}"));
                        return;
                    }
                }
            };
            input.insert(name.clone(), value);
        }
        s.try_request(&own, &op, input);
    });
    let mut line = vec![View::from(press)];
    // Beside the button, because what is under it may be out of sight.
    match &outcome {
        Some(Outcome::Waiting) => line.push(small("Waiting for the answer…").into()),
        Some(Outcome::Problem(why)) => {
            line.push(expanded(problem_text(why.clone())).into());
        }
        Some(Outcome::Answer(_)) => line.push(small("The answer is below.").into()),
        None => {}
    }
    if operation.method != Method::Get && operation.purpose != Purpose::Other {
        line.push(small("This really changes something at the service.").into());
    }
    rows.push(row(line).spacing(8.0).cross(CrossAlign::Center).into());
    (rows, outcome)
}

fn try_part(cx: &BuildCtx, at: &Request, source: &DataSource, operation: &Operation) -> View {
    let studio = &at.studio;
    let (mut rows, outcome) = try_it(studio, source, operation);
    rows.push(studio.data.trials.view(cx));
    if let Some(Outcome::Answer(answer)) = outcome {
        rows.push(answer_view(at, operation, Rc::new(answer)));
    }
    part(
        "Try it",
        "Sends this request now, with the real service. Nothing is sent before you press the \
         button.",
        rows,
    )
}

fn answer_view(at: &Request, operation: &Operation, answer: Rc<Value>) -> View {
    let studio = &at.studio;
    let look = studio.data.look.get();
    let state = studio.data.look;
    let rows = rows_at(&answer, &operation.rows_path);
    let mut parts = vec![kept(
        300.0,
        choices(
            "How the answer is shown",
            &[
                (Look::Parts, "Parts"),
                (Look::Table, "Table"),
                (Look::Text, "Text"),
            ],
            look,
            move |to| state.set(to),
        ),
    )];
    match look {
        Look::Text => parts.push(as_text(&answer)),
        Look::Table if rows.is_empty() => parts.push(
            small("There are no records at this place. Choose the list under “Parts”.").into(),
        ),
        Look::Table => {
            parts.push(table_of(&rows, &fields_of(&rows), "The answer as a table"));
        }
        Look::Parts => {
            let all = lines(&answer);
            let has_list = all.iter().any(|line| line.records.is_some());
            if has_list {
                parts.push(hint());
            } else {
                parts.push(small("There is no list of records in this answer.").into());
            }
            let chosen = operation.rows_path.clone();
            let (own, value) = (at.clone(), answer.clone());
            parts.push(tree(
                &all,
                move |line| line.records.is_some() && line.path == chosen,
                |line| line.records.is_some(),
                move |line, _| own.choose_list(&value, &line.path),
            ));
        }
    }
    if !rows.is_empty() {
        let own = at.clone();
        let count = rows.len().min(EXAMPLES);
        parts.push(
            row([
                View::from(push("Use as example rows", true).on_press(move |_| {
                    let taken: Vec<_> = rows.iter().take(EXAMPLES).cloned().collect();
                    let done = own.studio.change_source(&own.source, None, |source| {
                        source.sample_rows = taken;
                    });
                    if done.is_ok() {
                        own.studio.say(
                            ToastTone::Success,
                            super::grid::rows_words(count, "taken as examples"),
                        );
                    }
                    own.studio.tell(done);
                })),
                small("They become part of the project, so do not take private ones.").into(),
            ])
            .spacing(8.0)
            .cross(CrossAlign::Center)
            .into(),
        );
    }
    column(parts).spacing(6.0).cross(CrossAlign::Stretch).into()
}

impl Request {
    /// The rows are at this place: finds out which fields they have.
    fn choose_list(&self, answer: &Value, path: &str) {
        let Some(list) = answer.at_path(path) else {
            return;
        };
        // The importer knows how to tell the fields, their kinds and the key.
        let read = import::answer(&list.to_json().to_string(), "https://example.com/rows");
        let found = match read.map(|read| read.sources.into_iter().next()) {
            Ok(Some(found)) => found,
            Ok(None) => return,
            Err(why) => {
                self.studio.say(ToastTone::Warning, why.to_string());
                return;
            }
        };
        let (at, path) = (self.index, path.to_string());
        let count = found.fields.len();
        let done = self.studio.change_source(&self.source, None, |source| {
            let SourceKind::Rest(rest) = &mut source.kind else {
                return;
            };
            let Some(operation) = rest.operations.get_mut(at) else {
                return;
            };
            operation.rows_path = path;
            if operation.purpose == Purpose::List {
                // What somebody wrote about a field stays.
                let old = std::mem::take(&mut source.fields);
                source.fields = found
                    .fields
                    .into_iter()
                    .map(|new| {
                        old.iter()
                            .find(|f| f.name == new.name)
                            .cloned()
                            .unwrap_or(new)
                    })
                    .collect();
                source.key_field = found.key_field;
            }
        });
        if done.is_ok() {
            self.studio.say(
                ToastTone::Success,
                format!("The list is chosen, with {count} fields"),
            );
        }
        self.studio.tell(done);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_can_be_typed_and_come_back_the_same() {
        for text in ["words", "=input.name", "{input.id} and more", "[1,2]", ""] {
            let value = read_value(text).unwrap();
            assert_eq!(shown_value(&value), text, "{text}");
        }
        let nested = read_value(r#"{"a":{"$formula":"input.a"}}"#).unwrap();
        assert_eq!(nested.field("a"), Some(&Value::formula("input.a")));
        assert_eq!(read_value(&shown_value(&nested)).unwrap(), nested);
        assert!(read_value("=1 +").is_err());
        assert!(read_value("[1,").is_err());
    }

    #[test]
    fn a_new_request_follows_the_list() {
        let mut rest = RestSource::default();
        rest.operations.push(Operation::new(
            "List",
            Purpose::List,
            Method::Get,
            "/people",
        ));
        let change = new_request(&rest, Purpose::Update);
        assert_eq!(change.path, "/people/{input.id}");
        assert_eq!(new_request(&rest, Purpose::List).name, "List 2");
    }
}
