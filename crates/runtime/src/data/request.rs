//! Makes the request of an operation: fills in the formulas and puts every
//! value into the address in a form that cannot change its meaning.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use studio_model::formula::{eval, eval_text, parse_template, resolve_template, TemplatePart};
use studio_model::source::{origin, HeaderValue, Operation, RestSource};
use studio_model::{BodyKind, Pagination, Scope, Value};

use super::oauth::Token;
use super::rest::{Body, Call, Part};
use super::{Failure, Limits};
use crate::watch::Trace;

/// What the application knows that must stay between it and one service.
#[derive(Clone, Default)]
pub(crate) struct Private {
    /// Secrets by the name in the project.
    pub secrets: Vec<(String, String)>,
    pub token: Option<Arc<Token>>,
    /// The files a person chose, the only ones that may be sent.
    pub files: BTreeSet<String>,
}

/// Works out everything of a request while the values are at hand.
pub(crate) fn prepare(
    title: &str,
    rest: &RestSource,
    operation: &Operation,
    private: &Private,
    scope: &dyn Scope,
    limits: Limits,
) -> Result<Call, Failure> {
    let wrong = |what: &str, why: &dyn std::fmt::Display| {
        Failure::new(format!(
            "{what} of “{}” cannot be worked out: {why}",
            operation.name
        ))
    };
    let base = rest.base_url.trim().trim_end_matches('/');
    let Some(origin) = origin(base) else {
        return Err(Failure::new(format!(
            "“{title}” has no usable address. It must start with https://."
        )));
    };
    if base.contains(['?', '#']) {
        return Err(Failure::new(format!(
            "The address of “{title}” may not have a ? or a #. Put them in the path or in the \
             query of an operation."
        )));
    }
    let path = path(&operation.path, scope).map_err(|why| wrong("The path", &why))?;
    let mut url = base.to_string();
    if !path.is_empty() && !path.starts_with(['/', '?']) {
        url.push('/');
    }
    url.push_str(&path);

    let secret = |name: &str| {
        let known = private.secrets.iter().find(|(known, _)| known == name);
        known.map(|(_, value)| value.clone()).ok_or_else(|| {
            Failure::new(format!(
                "“{title}” needs “{name}”. Restart the application to enter it."
            ))
        })
    };
    let mut secret_query = Vec::new();
    for item in &operation.query {
        if let Some(name) = &item.secret {
            secret_query.push((item.name.clone(), secret(name)?));
            continue;
        }
        let value = resolve_template(&item.value, scope)
            .map_err(|error| wrong("The query", &error.message))?;
        if !value.is_empty() {
            add_query(&mut url, &item.name, &value.to_text());
        }
    }

    let mut headers = Vec::new();
    let mut secret_headers = Vec::new();
    for header in &rest.headers {
        match &header.value {
            HeaderValue::Text(text) => {
                let value =
                    eval_text(text, scope).map_err(|error| wrong("A header", &error.message))?;
                headers.push((header.name.clone(), value));
            }
            HeaderValue::Secret {
                secret: name,
                prefix,
                ..
            } => {
                let value = secret(name)?;
                secret_headers.push((header.name.clone(), format!("{prefix}{value}")));
            }
        }
    }
    let body = resolve_template(&operation.sent_body(), scope)
        .map_err(|error| wrong("What is sent", &error.message))?;
    let body = if body.is_empty() {
        None
    } else {
        Some(written(operation, body, private)?)
    };
    Ok(Call {
        title: title.to_string(),
        method: operation.method,
        url,
        origin,
        headers,
        secret_headers,
        secret_query,
        token: private.token.clone(),
        body,
        rows_path: operation.rows_path.clone(),
        pagination: Pagination::None,
        limits,
        trace: Trace::default(),
    })
}

/// The body in the form the service wants.
fn written(operation: &Operation, body: Value, private: &Private) -> Result<Body, Failure> {
    if operation.body_kind == BodyKind::Json {
        return Ok(Body::Ready(
            "application/json".into(),
            body.to_json().to_string().into_bytes(),
        ));
    }
    let Value::Record(fields) = body else {
        return Err(Failure::new(format!(
            "“{}” can only send a record with fields as a form.",
            operation.name
        )));
    };
    // A list is the same field several times, as in a web page.
    let mut pairs: Vec<(String, Value)> = Vec::new();
    for (name, value) in fields {
        match value {
            Value::List(items) => pairs.extend(items.into_iter().map(|item| (name.clone(), item))),
            Value::Empty => {}
            value => pairs.push((name, value)),
        }
    }
    let text = |value: &Value| match value {
        Value::Record(_) | Value::List(_) => value.to_json().to_string(),
        // What a program expects, not what a person reads.
        Value::Bool(yes) => yes.to_string(),
        value => value.to_text(),
    };
    if operation.body_kind == BodyKind::Form {
        let pairs: Vec<String> = pairs
            .iter()
            .map(|(name, value)| format!("{}={}", encode(name), encode(&text(value))))
            .collect();
        return Ok(Body::Ready(
            "application/x-www-form-urlencoded".into(),
            pairs.join("&").into_bytes(),
        ));
    }
    let mut parts = Vec::new();
    for (name, value) in pairs {
        if !operation.files.contains(&name) {
            parts.push(Part::Text(name, text(&value)));
            continue;
        }
        let path = value.to_text();
        if path.is_empty() {
            continue;
        }
        // A text from somewhere else must not send away a file of this
        // computer.
        if !private.files.contains(&path) {
            return Err(Failure::new(format!(
                "Choose the file for “{name}” again. Only a file that you chose can be sent."
            )));
        }
        parts.push(Part::File(name, PathBuf::from(path)));
    }
    Ok(Body::Parts(parts))
}

/// The path with every value percent-encoded by itself, so a value with a `/`
/// or a `?` stays one value.
fn path(template: &str, scope: &dyn Scope) -> Result<String, String> {
    let mut path = String::new();
    for part in parse_template(template.trim()).map_err(|error| error.message)? {
        match part {
            TemplatePart::Text(text) => path.push_str(&text),
            TemplatePart::Formula(expr) => {
                let value = eval(&expr, scope).map_err(|error| error.message)?;
                // `/customers/{input.id}` without an id would mean all of them.
                if value.is_empty() {
                    return Err("a value in it is empty.".into());
                }
                path.push_str(&encode(&value.to_text()));
            }
        }
    }
    let folders = path.split(['?', '#']).next().unwrap_or_default();
    if folders
        .split(['/', '\\'])
        .any(|part| matches!(part, "." | ".."))
    {
        return Err("a part of it is only dots.".into());
    }
    Ok(path)
}

pub(crate) fn add_query(url: &mut String, name: &str, value: &str) {
    url.push(if url.contains('?') { '&' } else { '?' });
    url.push_str(&encode(name));
    url.push('=');
    url.push_str(&encode(value));
}

/// Percent-encodes everything that is not a letter, a digit or `-._~`.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::source::{Header, QueryItem};
    use studio_model::{Method, Purpose};

    struct Input(Value);

    impl Scope for Input {
        fn get(&self, name: &str) -> Option<Value> {
            (name == "input").then(|| self.0.clone())
        }
    }

    fn input(id: impl Into<Value>) -> Input {
        Input(Value::Record([("id".to_string(), id.into())].into()))
    }

    fn call(path: &str, id: impl Into<Value>) -> Result<Call, Failure> {
        let rest = RestSource {
            base_url: "https://api.example.com/v1/".into(),
            ..RestSource::default()
        };
        let mut operation = Operation::new("Read", Purpose::Other, Method::Get, path);
        operation.query = vec![
            QueryItem::new("q", "{input.id}"),
            QueryItem::new("empty", Value::Empty),
        ];
        prepare(
            "customers",
            &rest,
            &operation,
            &Private::default(),
            &input(id),
            Limits::default(),
        )
    }

    #[test]
    fn a_key_goes_only_where_nobody_can_read_it_on_the_way() {
        use studio_model::source::is_private_address;
        for good in [
            "https://api.example.com/v1",
            "http://127.0.0.1:8080",
            "http://localhost",
            "http://[::1]",
            "http://[::1]:3000/",
        ] {
            assert!(is_private_address(good), "{good}");
        }
        for bad in [
            "http://api.example.com",
            "http://192.168.1.10",
            "http://10.0.0.5:80",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "http://127.0.0.1.example.com",
            "ftp://localhost",
            "",
        ] {
            assert!(!is_private_address(bad), "{bad}");
        }
    }

    #[test]
    fn a_value_in_an_address_stays_one_value() {
        let url = |id: &str| call("/customers/{input.id}", id).unwrap().url;
        assert_eq!(url("7"), "https://api.example.com/v1/customers/7?q=7");
        assert_eq!(
            url("a/b?c&d=ü"),
            "https://api.example.com/v1/customers/a%2Fb%3Fc%26d%3D%C3%BC?q=a%2Fb%3Fc%26d%3D%C3%BC"
        );
        for bad in ["..", ".", ""] {
            let error = call("/customers/{input.id}", bad).err().unwrap();
            assert!(error.message.contains("The path"), "{bad}: {error:?}");
        }
        assert!(call("/a/{input.id}.", ".").is_err());
    }

    #[test]
    fn secrets_are_kept_apart_from_the_other_headers() {
        let rest = RestSource {
            base_url: "https://api.example.com".into(),
            headers: vec![
                Header::new("X-Client", HeaderValue::text("studio {input.id}")),
                Header::new("X-Key", HeaderValue::secret("api key", "Key ")),
            ],
            ..RestSource::default()
        };
        let operation = Operation::new("Read", Purpose::Other, Method::Get, "things");
        let mut private = Private::default();
        let make = |private: &Private| {
            prepare(
                "things",
                &rest,
                &operation,
                private,
                &input(1),
                Limits::default(),
            )
        };
        assert!(make(&private).err().unwrap().message.contains("api key"));
        private.secrets.push(("api key".into(), "s3cret".into()));
        let call = make(&private).unwrap();
        assert_eq!(
            call.headers,
            [("X-Client".to_string(), "studio 1".to_string())]
        );
        assert_eq!(
            call.secret_headers,
            [("X-Key".to_string(), "Key s3cret".to_string())]
        );
        assert_eq!(call.url, "https://api.example.com/things");
    }
}
