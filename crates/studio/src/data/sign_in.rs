//! How people sign in to the application: with a request of a web service, or
//! on a page of the service in the browser.

use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::item;
use studio_model::document::Project;
use studio_model::{Edit, Method, OAuth, ProjectSettings, SignIn, SourceKind, Value};

use super::answer::{lines, tree};
use super::editor::{frame, kept, part};
use super::needs::inputs_of;
use super::service::try_it;
use super::trial::Outcome;
use crate::kit::*;
use crate::studio::Studio;

pub(crate) const TITLE: &str = "Signing in";

impl Studio {
    /// Opens the settings for signing in.
    pub fn edit_sign_in(&self) {
        self.finish_typing();
        self.data.start_over();
        self.open_panel(TITLE, 760.0, view);
    }

    fn change_sign_in(
        &self,
        field: Option<&str>,
        change: impl FnOnce(&mut Option<SignIn>),
    ) -> Result<(), String> {
        let Some(mut settings) = self.peek(ProjectSettings::of) else {
            return Ok(());
        };
        change(&mut settings.sign_in);
        if field.is_none() {
            self.finish_typing();
        }
        self.edit_typing(
            field.unwrap_or("sign in"),
            "Change signing in",
            vec![Edit::UpdateProject {
                settings: Box::new(settings),
            }],
        )
    }

    /// Adds a page that asks for what the request wants, and uses it.
    fn make_sign_in_page(&self) {
        let made = self.peek(|p| {
            let sign_in = p.sign_in.as_ref()?;
            let inputs = match (&sign_in.oauth, p.source(&sign_in.source)) {
                (None, Some(source)) => inputs_of(source, &sign_in.operation),
                _ => Vec::new(),
            };
            Some(studio_model::pages::page_for_sign_in(p, &inputs))
        });
        let Some(edits) = made.flatten() else {
            return;
        };
        if self
            .edit_all("Make the pages for signing in", edits)
            .is_some()
        {
            self.say(
                silka::widgets::ToastTone::Success,
                "The pages are made, and all others now need signing in.",
            );
        }
    }

    fn set_sign_in(&self, change: impl FnOnce(&mut SignIn)) {
        let done = self.change_sign_in(None, |sign_in| {
            if let Some(sign_in) = sign_in {
                change(sign_in);
            }
        });
        self.tell(done);
    }
}

/// What signing in starts with: the request that looks like it in any web
/// service, or else the first service, and the first page anybody may open.
fn first_guess(project: &Project) -> Option<SignIn> {
    let words = ["login", "log in", "sign in", "signin", "token", "auth"];
    let services = || {
        project
            .sources
            .iter()
            .filter_map(|source| match &source.kind {
                SourceKind::Rest(rest) => Some((source, rest)),
                _ => None,
            })
    };
    let request = services().find_map(|(source, rest)| {
        let found = rest.operations.iter().find(|op| {
            let text = format!("{} {}", op.name, op.path).to_lowercase();
            op.method == Method::Post && words.iter().any(|word| text.contains(word))
        });
        found.map(|op| (source, op.name.as_str()))
    });
    let (source, operation) = request.or_else(|| Some((services().next()?.0, "")))?;
    let page = project
        .pages
        .iter()
        .find(|p| {
            let name = p.name.to_lowercase();
            words.iter().any(|word| name.contains(word)) && !p.needs_sign_in
        })
        .or_else(|| project.pages.iter().find(|p| !p.needs_sign_in))?;
    Some(SignIn::new(&source.name, operation, page.id.clone()))
}

fn text(
    studio: &Studio,
    what: &'static str,
    label: &str,
    saved: &str,
    hint: &str,
    set: impl Fn(&mut SignIn, &str) + 'static,
) -> View {
    let s = studio.clone();
    let field = format!("sign in {what}");
    kept(
        380.0,
        bound_input(
            studio,
            &field.clone(),
            label,
            saved.into(),
            hint,
            move |text| {
                s.change_sign_in(Some(&field), |sign_in| {
                    if let Some(sign_in) = sign_in {
                        set(sign_in, text);
                    }
                })
            },
        ),
    )
}

fn oauth_text(
    studio: &Studio,
    what: &'static str,
    label: &str,
    saved: &str,
    hint: &str,
    set: fn(&mut OAuth) -> &mut String,
) -> View {
    text(studio, what, label, saved, hint, move |sign_in, text| {
        if let Some(oauth) = &mut sign_in.oauth {
            *set(oauth) = text.trim().into();
        }
    })
}

fn view(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let known = studio
        .read(|p| {
            let services: Vec<String> = p
                .sources
                .iter()
                .filter(|s| matches!(s.kind, SourceKind::Rest(_)))
                .map(|s| s.name.clone())
                .collect();
            let pages: Vec<(String, String)> = p
                .pages
                .iter()
                .map(|page| (page.id.clone(), page.name.clone()))
                .collect();
            (p.sign_in.clone(), services, pages)
        })
        .unwrap_or_default();
    let (sign_in, services, pages) = known;
    if services.is_empty() {
        let s = studio.clone();
        return stretched([
            nothing(
                "Signing in needs a web service",
                "It checks who somebody is. Add the web service first, then come back here.",
            ),
            row([View::from(
                push("Read a web service…", true).on_press(move |_| s.import_service()),
            )])
            .into(),
        ]);
    }
    let on = {
        let s = studio.clone();
        row([
            small_switch("People sign in", sign_in.is_some(), move |on| {
                let new = if on {
                    s.peek(first_guess).flatten()
                } else {
                    None
                };
                let done = s.change_sign_in(None, |sign_in| *sign_in = new);
                s.tell(done);
            }),
            pad(
                edges(4.0, 0.0, 0.0, 0.0),
                body("People sign in before they see protected pages"),
            )
            .into(),
        ])
        .spacing(8.0)
    };
    let Some(sign_in) = sign_in else {
        return stretched([
            on.into(),
            gap(0.0, 8.0),
            small(
                "After turning this on, choose for each page whether it needs signing in. That is \
                 in the settings of the page.",
            )
            .into(),
        ]);
    };
    let service = {
        let s = studio.clone();
        popup_button(
            &studio,
            "Service",
            body(&sign_in.source),
            &sign_in.source,
            move || services.iter().map(|one| item(one, one).into()).collect(),
            move |name: &str| {
                let name = name.to_string();
                s.data.trials.stop();
                s.set_sign_in(|sign_in| {
                    sign_in.source = name;
                    sign_in.operation.clear();
                });
            },
        )
    };
    let page = {
        let s = studio.clone();
        let name = pages.iter().find(|(id, _)| *id == sign_in.page).cloned();
        let shown = name.as_ref().map_or_else(
            || body("This page is gone").text_color(ColorToken::Destructive),
            |(_, name)| body(name),
        );
        popup_button(
            &studio,
            "Page for signing in",
            shown,
            name.as_ref().map_or("", |(_, name)| name.as_str()),
            move || {
                pages
                    .iter()
                    .map(|(id, name)| item(id, name).into())
                    .collect()
            },
            move |id: &str| s.set_sign_in(|sign_in| sign_in.page = id.into()),
        )
    };
    let source = studio
        .read(|p| p.source(&sign_in.source).cloned())
        .flatten();
    let operations: Vec<String> = match source.as_ref().map(|s| &s.kind) {
        Some(SourceKind::Rest(rest)) => rest.operations.iter().map(|op| op.name.clone()).collect(),
        _ => Vec::new(),
    };
    let is_oauth = sign_in.oauth.is_some();
    let operation = {
        let s = studio.clone();
        let shown = if sign_in.operation.is_empty() {
            faint(if is_oauth { "None" } else { "Choose one" }).size(13.0)
        } else if operations.contains(&sign_in.operation) {
            body(&sign_in.operation)
        } else {
            body(format!("{} (is gone)", sign_in.operation)).text_color(ColorToken::Destructive)
        };
        popup_button(
            &studio,
            "Request",
            shown,
            &sign_in.operation,
            move || {
                let none = is_oauth.then(|| item("", "None").into());
                none.into_iter()
                    .chain(operations.iter().map(|op| item(op, op).into()))
                    .collect()
            },
            move |name: &str| {
                s.data.trials.stop();
                s.set_sign_in(|sign_in| sign_in.operation = name.into());
            },
        )
    };
    let way = {
        let s = studio.clone();
        choices(
            "How people sign in",
            &[
                (false, "Name and password here"),
                (true, "In the browser (OAuth)"),
            ],
            is_oauth,
            move |oauth| {
                s.data.trials.stop();
                s.set_sign_in(|sign_in| {
                    if oauth != sign_in.oauth.is_some() {
                        sign_in.oauth = oauth.then(OAuth::default);
                        sign_in.operation.clear();
                    }
                });
            },
        )
    };
    let make = {
        // What the page has to ask for is in the request.
        let ready = is_oauth || !sign_in.operation.is_empty();
        let s = studio.clone();
        push("Make the pages", ready).on_press(move |_| s.make_sign_in_page())
    };
    let mut parts = vec![
        on.into(),
        gap(0.0, 12.0),
        part(
            "Where",
            "",
            vec![
                named("Service", kept(260.0, service)),
                named("Way", kept(380.0, way)),
            ],
        ),
    ];
    if let Some(oauth) = &sign_in.oauth {
        parts.push(part(
            "The page of the service",
            "The service gives you these when you register the application there. As the address \
             to come back to, register http://127.0.0.1 with the port below. An application on a \
             computer has no secret of its own, so none is asked for.",
            vec![
                named(
                    "Sign-in page",
                    oauth_text(
                        &studio,
                        "authorize",
                        "Sign-in page",
                        &oauth.authorize_url,
                        "https://login.example.com/authorize",
                        |o| &mut o.authorize_url,
                    ),
                ),
                named(
                    "Token address",
                    oauth_text(
                        &studio,
                        "token url",
                        "Token address",
                        &oauth.token_url,
                        "https://login.example.com/token",
                        |o| &mut o.token_url,
                    ),
                ),
                named(
                    "Client ID",
                    oauth_text(&studio, "client", "Client ID", &oauth.client_id, "", |o| {
                        &mut o.client_id
                    }),
                ),
                named(
                    "May do",
                    oauth_text(
                        &studio,
                        "scopes",
                        "What the application may do",
                        &oauth.scopes,
                        "openid profile",
                        |o| &mut o.scopes,
                    ),
                ),
                named("Port", port(&studio, oauth)),
            ],
        ));
    }
    parts.push(part(
        if is_oauth {
            "Who signed in"
        } else {
            "The request"
        },
        if is_oauth {
            "A request that says who the person is. Leave it out if you do not show it."
        } else {
            "It gets the name and the password, and answers with a token."
        },
        vec![named("Request", kept(260.0, operation))],
    ));
    parts.push(part(
        "The page",
        "What people see until they are signed in. The Studio can make one that asks for what the request wants, and one to sign out.",
        vec![named(
            "Page",
            row([kept(260.0, page), make.into()]).spacing(6.0),
        )],
    ));
    let mut places: Vec<View> = Vec::new();
    if !is_oauth {
        places.push(named(
            "The token",
            text(
                &studio,
                "token",
                "Where the token is",
                &sign_in.token_path,
                "data.token",
                |s, text| s.token_path = text.trim().into(),
            ),
        ));
    }
    places.push(named(
        "The person",
        text(
            &studio,
            "user",
            "Where the person is",
            &sign_in.user_path,
            "data.user",
            |s, text| s.user_path = text.trim().into(),
        ),
    ));
    places.push(named(
        "The roles",
        text(
            &studio,
            "roles",
            "Where the roles are",
            &sign_in.roles_path,
            "data.user.roles",
            |s, text| s.roles_path = text.trim().into(),
        ),
    ));
    parts.push(part(
        "In the answer",
        "Try the request below and click the parts of the answer, or type where they are.",
        places,
    ));
    parts.push(part(
        "With every request after that",
        "",
        vec![
            named(
                "Header",
                text(
                    &studio,
                    "header",
                    "Header with the token",
                    &sign_in.header,
                    "Authorization",
                    |s, text| s.header = text.trim().into(),
                ),
            ),
            named(
                "Before the token",
                text(
                    &studio,
                    "prefix",
                    "Before the token",
                    &sign_in.prefix,
                    "Bearer ",
                    |s, text| s.prefix = text.into(),
                ),
            ),
        ],
    ));
    if is_oauth {
        parts.push(
            small(
                "Signing in with the browser is tried in the preview, because it needs the \
                 page of the service.",
            )
            .into(),
        );
    } else if let Some(source) = &source {
        let operation = match &source.kind {
            SourceKind::Rest(rest) => rest.operation(&sign_in.operation),
            _ => None,
        };
        if let Some(operation) = operation {
            let (mut rows, outcome) = try_it(&studio, source, operation);
            rows.push(studio.data.trials.view(cx));
            if let Some(Outcome::Answer(answer)) = outcome {
                rows.extend(found_parts(&studio, &sign_in, &answer));
                rows.push(parts_of(&studio, &sign_in, &answer));
            }
            parts.push(part(
                "Try it",
                "Sends this request now. The name and the password are not kept.",
                rows,
            ));
        }
    }
    frame(&studio, Vec::new(), stretched(parts))
}

fn port(studio: &Studio, oauth: &OAuth) -> View {
    let s = studio.clone();
    let saved = oauth.port.map(|p| p.to_string()).unwrap_or_default();
    kept(
        120.0,
        bound_input(
            studio,
            "sign in port",
            "Port",
            saved,
            "Any free one",
            move |text| {
                let text = text.trim();
                let port = match text {
                    "" => None,
                    _ => Some(
                        text.parse::<u16>()
                            .ok()
                            .filter(|p| *p > 0)
                            .ok_or("A port is a number up to 65535.")?,
                    ),
                };
                s.change_sign_in(Some("sign in port"), |sign_in| {
                    if let Some(oauth) = sign_in.as_mut().and_then(|s| s.oauth.as_mut()) {
                        oauth.port = port;
                    }
                })
            },
        ),
    )
}

/// The parts of an answer that services usually give these names. Empty where
/// there is none.
#[derive(Debug, Default, PartialEq)]
struct Parts {
    token: String,
    user: String,
    roles: String,
}

fn look_for(answer: &Value, path: &str, found: &mut Parts) {
    let Value::Record(fields) = answer else {
        return;
    };
    for (name, value) in fields {
        let path = match path {
            "" => name.clone(),
            _ => format!("{path}.{name}"),
        };
        let word: String = name.to_lowercase().replace(['_', '-'], "");
        let place = match (word.as_str(), value) {
            ("token" | "accesstoken" | "authtoken" | "jwt" | "bearertoken", Value::Text(_)) => {
                &mut found.token
            }
            ("user" | "account" | "profile" | "person" | "member", Value::Record(_)) => {
                &mut found.user
            }
            ("roles" | "role" | "groups", Value::List(_) | Value::Text(_)) => &mut found.roles,
            _ => {
                look_for(value, &path, found);
                continue;
            }
        };
        if place.is_empty() {
            place.clone_from(&path);
        }
        look_for(value, &path, found);
    }
}

/// Offers what was found when the token is not where the settings say.
fn found_parts(studio: &Studio, sign_in: &SignIn, answer: &Value) -> Option<View> {
    if matches!(answer.at_path(&sign_in.token_path), Some(Value::Text(_))) {
        return None;
    }
    let mut found = Parts::default();
    look_for(answer, "", &mut found);
    if found.token.is_empty() {
        return None;
    }
    let mut text = format!("This looks right: the token is in {}", found.token);
    for (what, path) in [("the person", &found.user), ("the roles", &found.roles)] {
        if !path.is_empty() {
            text.push_str(&format!(", {what} in {path}"));
        }
    }
    text.push('.');
    let s = studio.clone();
    let take = push("Use these parts", true).on_press(move |_| {
        s.set_sign_in(|sign_in| {
            sign_in.token_path.clone_from(&found.token);
            sign_in.user_path.clone_from(&found.user);
            sign_in.roles_path.clone_from(&found.roles);
        });
    });
    Some(stretched([
        small(text).into(),
        row([View::from(take)]).into(),
    ]))
}

/// The answer to a sign-in. A press asks what the part is.
fn parts_of(studio: &Studio, sign_in: &SignIn, answer: &Value) -> View {
    let all = lines(answer);
    let known = [
        sign_in.token_path.clone(),
        sign_in.user_path.clone(),
        sign_in.roles_path.clone(),
    ];
    let s = studio.clone();
    tree(
        &all,
        move |line| !line.path.is_empty() && known.contains(&line.path),
        |line| !line.path.is_empty(),
        move |line, press| {
            let (own, path) = (s.clone(), line.path.clone());
            s.popup_under(
                press.rect,
                vec![
                    item("token", "This is the token").into(),
                    item("user", "This is the person").into(),
                    item("roles", "These are the roles").into(),
                ],
                move |what| {
                    own.set_sign_in(|sign_in| match what {
                        "token" => sign_in.token_path = path.clone(),
                        "user" => sign_in.user_path = path.clone(),
                        _ => sign_in.roles_path = path.clone(),
                    });
                },
            );
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_an_answer_are_recognised() {
        let read = |json| {
            let mut found = Parts::default();
            look_for(&Value::from_json(json), "", &mut found);
            (found.token, found.user, found.roles)
        };
        let answer = serde_json::json!({"status": "ok", "data": {"access_token": "x",
            "refresh_token": "y", "user": {"name": "Ann", "roles": ["desk"]}}});
        let paths = ("data.access_token", "data.user", "data.user.roles");
        assert_eq!(
            read(answer),
            (paths.0.into(), paths.1.into(), paths.2.into())
        );
        let answer = serde_json::json!({"JWT": "x", "token": {"id": 4}});
        assert_eq!(read(answer), ("JWT".into(), String::new(), String::new()));
    }
}
