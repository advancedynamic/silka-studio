//! What a proposal must never have, and what the user has to be told.

use std::collections::BTreeSet;

use studio_model::source::{
    exposed_secrets, is_private_address, origin, DataSource, Method, Operation, Purpose, QueryItem,
    RestSource, SourceKind,
};
use studio_model::{
    Action, Encryption, Header, HeaderValue, Node, NodeId, PageId, Project, Step, Value,
};

/// Whether a value is a password, a token or a key that is written out. `name`
/// is what the place is called; a value of a password is one whatever it looks
/// like.
pub fn is_secret(name: &str, text: &str) -> bool {
    value_is_secret(name, &Value::text(text))
}

pub(crate) fn value_is_secret(name: &str, value: &Value) -> bool {
    // The model knows how secrets look; a request with this value in it asks
    // for its opinion.
    let mut operation = Operation::new("a", Purpose::Other, Method::Get, "/");
    operation.query.push(QueryItem::new(name, value.clone()));
    let source = DataSource::new(
        "a",
        SourceKind::Rest(RestSource {
            operations: vec![operation],
            ..RestSource::default()
        }),
    );
    !exposed_secrets(&source).is_empty()
}

/// A text to send or to keep, with everything that looks like a key taken out.
pub fn without_secrets(text: &str) -> String {
    if !is_secret("", text) {
        return text.to_string();
    }
    text.split_inclusive(char::is_whitespace)
        .map(|word| {
            if is_secret("", word.trim()) {
                "(hidden) "
            } else {
                word
            }
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// A place in the project somebody can be shown.
pub type Spot = Option<(PageId, NodeId)>;

/// The kinds of address an application may open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    Safe,
    /// Others on the way can read it.
    Plain,
    /// Worked out while the application runs.
    Unknown,
    /// Runs a program or a script, or opens a file.
    Unsafe,
}

fn link(url: &Value) -> Link {
    let text = match url {
        Value::Text(text) => text.trim(),
        Value::Empty => return Link::Safe,
        _ => return Link::Unknown,
    };
    if text.is_empty() {
        return Link::Safe;
    }
    let small = text.to_lowercase();
    let known = |starts: &[&str]| starts.iter().any(|start| small.starts_with(start));
    if known(&["mailto:", "tel:"]) {
        Link::Safe
    } else if known(&["https://"]) {
        let host = text[8..].split(['/', '?', '#']).next().unwrap_or_default();
        if host.contains('{') {
            Link::Unknown
        } else if origin(text).is_some() {
            Link::Safe
        } else {
            Link::Unsafe
        }
    } else if known(&["http://"]) {
        if is_private_address(text) {
            Link::Safe
        } else {
            Link::Plain
        }
    } else if small.starts_with('{') {
        Link::Unknown
    } else {
        Link::Unsafe
    }
}

/// Every address a component or its actions open.
fn links(project: &Project) -> Vec<(Spot, Value)> {
    let mut found = Vec::new();
    for page in &project.pages {
        let root = Some((page.id.clone(), page.root.id.clone()));
        collect_links(&page.on_open, &root, &mut found);
        page.root.walk(&mut |node| {
            let spot = Some((page.id.clone(), node.id.clone()));
            if node.kind == "link" {
                found.push((spot.clone(), node.prop("url")));
            }
            for actions in node.events.values() {
                collect_links(actions, &spot, &mut found);
            }
        });
    }
    found
}

fn collect_links(actions: &[Action], spot: &Spot, found: &mut Vec<(Spot, Value)>) {
    for action in actions {
        action.walk(&mut |action| {
            if let Step::OpenLink { url } = &action.step {
                found.push((spot.clone(), url.clone()));
            }
        });
    }
}

/// Every value with the name of its place, where a secret could be written.
fn values<'a>(node: &'a Node, visit: &mut dyn FnMut(&str, &'a Value)) {
    for (key, value) in &node.props {
        let name = match (key.as_str(), node.prop("mode").as_text()) {
            ("value", Some("password")) => "password",
            // Words on the screen: “Password” as a label is not a secret.
            _ => "",
        };
        visit(name, value);
    }
    for actions in node.events.values() {
        action_values(actions, visit);
    }
}

fn action_values<'a>(actions: &'a [Action], visit: &mut dyn FnMut(&str, &'a Value)) {
    for action in actions {
        action.walk(&mut |action| match &action.step {
            Step::SetVariable { variable, value } => visit(variable, value),
            Step::CallSource { input, .. } | Step::SignIn { input, .. } => {
                for (key, value) in input {
                    visit(key, value);
                }
            }
            Step::CreateRecord { values, .. } | Step::UpdateRecord { values, .. } => {
                for (key, value) in values {
                    visit(key, value);
                }
            }
            step => {
                for value in step.values() {
                    visit("", value);
                }
            }
        });
    }
}

/// What must not be in a proposal, in words for the model. Things that were in
/// the project already are the business of the checker.
pub(crate) fn refused(before: &Project, after: &Project) -> Vec<String> {
    let mut found = BTreeSet::new();
    let mut old = Vec::new();
    for page in &before.pages {
        page.root
            .walk(&mut |node| values(node, &mut |_, value| old.push(value.clone())));
    }
    for page in &after.pages {
        let mut look = |place: &str, name: &str, value: &Value| {
            if value_is_secret(name, value) && !old.contains(value) {
                found.insert(format!(
                    "{place} on page “{}” has a password, token or key written out. Never write \
                     one; let the person type it in an input.",
                    page.id
                ));
            }
        };
        action_values(&page.on_open, &mut |name, value| {
            look("on_open", name, value)
        });
        page.root.walk(&mut |node| {
            values(node, &mut |name, value| look(&node.name, name, value));
        });
    }
    let old: Vec<Value> = links(before).into_iter().map(|(_, url)| url).collect();
    for (spot, url) in links(after) {
        if link(&url) == Link::Unsafe && !old.contains(&url) {
            let name = spot
                .and_then(|(_, node)| after.node(&node).map(|(_, node)| node.name.clone()))
                .unwrap_or_default();
            found.insert(format!(
                "{name} opens “{}”, which is not allowed. An address starts with https:// or \
                 mailto:.",
                url.to_text()
            ));
        }
    }
    let known: Vec<_> = before.sources.iter().flat_map(exposed_secrets).collect();
    for secret in after.sources.iter().flat_map(exposed_secrets) {
        if !known.contains(&secret) {
            found.insert(format!("{} {}", secret.message, secret.fix));
        }
    }
    for source in &after.sources {
        if before.sources.contains(source) {
            continue;
        }
        if let SourceKind::Rest(rest) = &source.kind {
            for operation in &rest.operations {
                // `https://good.com` with the path `.evil.com` or
                // `@evil.com` is another computer.
                let path = operation.path.trim();
                if !(path.is_empty() || path.starts_with(['/', '?'])) {
                    found.insert(format!(
                        "The path “{path}” of the web service “{}” has to start with /.",
                        source.name
                    ));
                }
            }
        }
    }
    found.into_iter().collect()
}

/// What the application would get in touch with that it did not before: the
/// user has to see each of these before accepting.
pub(crate) fn outside(before: &Project, after: &Project) -> Vec<(String, Spot)> {
    let mut found: Vec<(String, Spot)> = Vec::new();
    let mut add = |text: String, spot: Spot| {
        if !found.iter().any(|(known, _)| *known == text) {
            found.push((text, spot));
        }
    };
    let old: BTreeSet<String> = before.sources.iter().flat_map(contacts).collect();
    for source in &after.sources {
        for text in contacts(source) {
            if !old.contains(&text) {
                add(text, None);
            }
        }
    }
    let old: Vec<Value> = links(before).into_iter().map(|(_, url)| url).collect();
    for (spot, url) in links(after) {
        if old.contains(&url) || url.is_empty() {
            continue;
        }
        let text = url.to_text();
        match link(&url) {
            Link::Safe => add(format!("Opens {text}"), spot),
            Link::Plain => add(
                format!("Opens {text}, an address without protection: others on the way can read or change it"),
                spot,
            ),
            Link::Unknown => add(
                format!("Opens an address that is only known while the application runs: {text}"),
                spot,
            ),
            Link::Unsafe => add(format!("Opens {text}, which is not safe"), spot),
        }
    }
    found
}

/// Whom a data source talks to, and how.
fn contacts(source: &DataSource) -> Vec<String> {
    let name = &source.name;
    match &source.kind {
        SourceKind::Rest(rest) => {
            let place = origin(&rest.base_url).unwrap_or_else(|| {
                let end = rest
                    .base_url
                    .find(['?', '#'])
                    .unwrap_or(rest.base_url.len());
                rest.base_url[..end].to_string()
            });
            if place.is_empty() {
                return Vec::new();
            }
            let mut found = vec![format!("“{name}” gets and sends data at {place}")];
            if !is_private_address(&rest.base_url) {
                found.push(format!(
                    "The connection to {place} is not protected: others on the way can read what is sent"
                ));
            }
            for header in &rest.headers {
                if let Header {
                    value: HeaderValue::Secret { secret, .. },
                    ..
                } = header
                {
                    found.push(format!(
                        "“{name}” asks for the secret “{secret}” and sends it to {place}"
                    ));
                }
            }
            found
        }
        SourceKind::Database(database) => {
            if database.host.trim().is_empty() {
                return Vec::new();
            }
            let place = database.address();
            let mut found = vec![format!("“{name}” uses the database {place}")];
            if database.encryption == Encryption::Off {
                found.push(format!("The connection to {place} is not protected"));
            }
            found
        }
        SourceKind::Table(_) | SourceKind::Sample(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_taken_out_of_texts() {
        assert!(is_secret("password", "abc"));
        assert!(is_secret("", "sk_live_abcdefgh"));
        assert!(!is_secret("", "Enter your password"));
        assert!(!is_secret("password", ""));
        assert_eq!(
            without_secrets("Use sk_live_abcdefgh for this"),
            "Use (hidden) for this"
        );
        assert_eq!(without_secrets("Two  spaces\nstay"), "Two  spaces\nstay");
    }

    #[test]
    fn links_are_sorted_by_what_they_can_do() {
        for (text, wanted) in [
            ("https://example.com/a?b=1", Link::Safe),
            ("mailto:ana@example.com", Link::Safe),
            ("http://localhost:3000", Link::Safe),
            ("http://example.com", Link::Plain),
            ("HTTP://example.com", Link::Plain),
            ("{item.address}", Link::Unknown),
            ("https://{host}/x", Link::Unknown),
            ("https://good.com@evil.com", Link::Unsafe),
            ("javascript:alert(1)", Link::Unsafe),
            ("file:///etc/passwd", Link::Unsafe),
            ("example.com", Link::Unsafe),
        ] {
            assert_eq!(link(&text.into()), wanted, "{text}");
        }
        assert_eq!(link(&Value::formula("a")), Link::Unknown);
    }
}
