//! Makes the request of an operation: fills in the formulas and puts every
//! value into the address in a form that cannot change its meaning.

use studio_model::formula::{eval, eval_text, parse_template, resolve_template, TemplatePart};
use studio_model::source::{origin, HeaderValue, Operation, RestSource};
use studio_model::{Method, Pagination, Scope};

use super::rest::Call;
use super::{Failure, Limits};

/// What the application knows that must stay between it and one service.
#[derive(Clone, Default)]
pub(crate) struct Private {
    /// Secrets by the name in the project.
    pub secrets: Vec<(String, String)>,
    /// The header of the person who signed in.
    pub token: Option<(String, String)>,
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

    for item in &operation.query {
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
            HeaderValue::Secret { secret, prefix, .. } => {
                let Some((_, value)) = private.secrets.iter().find(|(name, _)| name == secret)
                else {
                    return Err(Failure::new(format!(
                        "“{title}” needs “{secret}”. Restart the application to enter it."
                    )));
                };
                secret_headers.push((header.name.clone(), format!("{prefix}{value}")));
            }
        }
    }
    secret_headers.extend(private.token.clone());

    let body = resolve_template(&operation.body, scope)
        .map_err(|error| wrong("What is sent", &error.message))?;
    let body = if body.is_empty() || operation.method == Method::Get {
        None
    } else {
        Some(body.to_json().to_string().into_bytes())
    };
    Ok(Call {
        title: title.to_string(),
        method: operation.method,
        url,
        origin,
        headers,
        secret_headers,
        body,
        rows_path: operation.rows_path.clone(),
        pagination: Pagination::None,
        limits,
    })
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
fn encode(text: &str) -> String {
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
    use studio_model::{Purpose, Value};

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
        private.token = Some(("Authorization".into(), "Bearer t".into()));
        let call = make(&private).unwrap();
        assert_eq!(
            call.headers,
            [("X-Client".to_string(), "studio 1".to_string())]
        );
        assert_eq!(call.secret_headers.len(), 2);
        assert_eq!(call.url, "https://api.example.com/things");
    }
}
