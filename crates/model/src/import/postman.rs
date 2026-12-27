//! Collections that were exported from Postman.

use serde_json::Value as Json;

use super::shape::Shape;
use super::{build, error, plain, ImportError, Imported, Request};
use crate::document::Value;
use crate::formula::field_path;
use crate::source::{BodyKind, Method};

const MOST: usize = 500;

pub(super) fn is_collection(json: &Json) -> bool {
    json["info"]["schema"]
        .as_str()
        .is_some_and(|schema| schema.contains("getpostman.com"))
        || (json["item"].is_array() && json["info"].is_object())
}

pub(super) fn read(json: &Json) -> Result<Imported, ImportError> {
    if !is_collection(json) {
        return Err(error(
            "This is not a Postman collection. In Postman, export one as “Collection v2.1”.",
        ));
    }
    let mut result = Imported::default();
    let mut variables: Vec<(String, String)> = Vec::new();
    for one in json["variable"].as_array().into_iter().flatten() {
        let name = one["key"].as_str().or(one["id"].as_str());
        if let (Some(name), Some(value)) = (name, one["value"].as_str()) {
            // Keys are not taken over, wherever they are.
            if !value.is_empty()
                && !crate::source::names_secret(name)
                && !crate::source::looks_secret(value)
            {
                variables.push((name.into(), value.into()));
            }
        }
    }
    let context = Context {
        variables: &variables,
    };
    let mut requests = Vec::new();
    let auth = &json["auth"];
    items(&json["item"], auth, &context, &mut requests, &mut result, 0);
    if requests.len() == MOST {
        result.note(format!("Only the first {MOST} requests were read."));
    }
    let title = json["info"]["name"].as_str().unwrap_or("service");
    build(title, requests, &mut result)?;
    Ok(result)
}

struct Context<'a> {
    variables: &'a [(String, String)],
}

impl Context<'_> {
    /// A text with the variables of the collection filled in. The others have
    /// to be given by the application.
    fn text(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once("{{") {
            let Some((name, after)) = after.split_once("}}") else {
                break;
            };
            out.push_str(&plain(before));
            let name = name.trim();
            match self.variables.iter().find(|(known, _)| known == name) {
                Some((_, value)) => out.push_str(&plain(value)),
                None => out.push_str(&format!(
                    "{{{}}}",
                    field_path("input", name.trim_start_matches('$'))
                )),
            }
            rest = after;
        }
        out.push_str(&plain(rest));
        out
    }

    fn value(&self, json: &Json) -> Value {
        match json {
            Json::String(text) => self.whole(text),
            Json::Array(items) => Value::List(items.iter().map(|one| self.value(one)).collect()),
            Json::Object(fields) => Value::Record(
                fields
                    .iter()
                    .map(|(name, one)| (name.clone(), self.value(one)))
                    .collect(),
            ),
            other => Value::from_json(other.clone()),
        }
    }

    /// `{{id}}` alone keeps the kind of its value.
    fn whole(&self, text: &str) -> Value {
        let name = text
            .strip_prefix("{{")
            .and_then(|rest| rest.strip_suffix("}}"))
            .map(str::trim)
            .filter(|name| !name.contains(['{', '}']));
        match name {
            Some(name) if !self.variables.iter().any(|(known, _)| known == name) => {
                Value::formula(field_path("input", name.trim_start_matches('$')))
            }
            _ => Value::text(self.text(text)),
        }
    }
}

fn items(
    list: &Json,
    auth: &Json,
    context: &Context,
    requests: &mut Vec<Request>,
    result: &mut Imported,
    depth: usize,
) {
    for item in list.as_array().into_iter().flatten() {
        if requests.len() >= MOST {
            return;
        }
        let own = [&item["request"]["auth"], &item["auth"]]
            .into_iter()
            .find(|auth| auth.is_object())
            .unwrap_or(auth);
        if item["item"].is_array() {
            if depth < 20 {
                items(&item["item"], own, context, requests, result, depth + 1);
            }
        } else if let Some(request) = request(item, own, context, result) {
            requests.push(request);
        }
    }
}

fn request(item: &Json, auth: &Json, context: &Context, result: &mut Imported) -> Option<Request> {
    let request = &item["request"];
    let name = item["name"].as_str().unwrap_or_default();
    // A request can be only an address.
    let url = if request.is_string() {
        request
    } else {
        &request["url"]
    };
    let raw = url.as_str().or(url["raw"].as_str())?;
    let method = request["method"].as_str().unwrap_or("GET");
    let Some(method) = method_of(method) else {
        result.note(format!("“{name}” was left out: it uses {method}."));
        return None;
    };
    let (address, query) = raw.split_once('?').unwrap_or((raw, ""));
    let address = address.split('#').next().unwrap_or_default();
    let mut address = context.text(address);
    if address.starts_with('{') {
        result.note(
            "The collection does not say where the service is. Enter its address in the settings \
             of the data.",
        );
        // The rest of the path is still right.
        let rest = address.split_once('}').map_or("", |(_, rest)| rest);
        address = rest.to_string();
    } else if !address.contains("://") {
        address = format!("https://{address}");
    }
    // `/customers/:id` is the other way to write a part that changes.
    let start = address.find("://").map_or(0, |at| at + 3);
    let parts: Vec<String> = address[start..]
        .split('/')
        .map(|part| match part.strip_prefix(':') {
            Some(name) if !name.is_empty() => super::from_input(name),
            _ => part.to_string(),
        })
        .collect();
    address = format!("{}{}", &address[..start], parts.join("/"));

    let mut out = Request::new(name, method, address.trim_end_matches('/'));
    if let Some(items) = url["query"].as_array() {
        for one in items.iter().filter(|one| one["disabled"] != true) {
            if let Some(key) = one["key"].as_str() {
                let value = context.whole(one["value"].as_str().unwrap_or_default());
                out.query_item(key, value, result);
            }
        }
    } else {
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            out.query_item(key, context.whole(value), result);
        }
    }
    for header in request["header"].as_array().into_iter().flatten() {
        if header["disabled"] != true {
            let key = header["key"].as_str().unwrap_or_default();
            let value = context.text(header["value"].as_str().unwrap_or_default());
            out.header(key, &value, result);
        }
    }
    sign(auth, &mut out, result);
    body(&request["body"], context, &mut out);
    let answers = item["response"].as_array().into_iter().flatten();
    let good = answers
        .filter(|answer| (200..300).contains(&answer["code"].as_u64().unwrap_or(200)))
        .find_map(|answer| serde_json::from_str::<Json>(answer["body"].as_str()?).ok());
    if let Some(good) = good {
        out.sample = Value::from_json(good);
        out.answer = Some(Shape::of(&out.sample));
    }
    Some(out)
}

pub(super) fn method_of(text: &str) -> Option<Method> {
    Some(match text.to_uppercase().as_str() {
        "GET" => Method::Get,
        "POST" => Method::Post,
        "PUT" => Method::Put,
        "PATCH" => Method::Patch,
        "DELETE" => Method::Delete,
        _ => return None,
    })
}

/// The settings of Postman for signing in. Their values stay where they are.
fn sign(auth: &Json, request: &mut Request, result: &mut Imported) {
    let kind = auth["type"].as_str().unwrap_or_default();
    // A list of keys and values, or in older files a record.
    let setting = |name: &str| -> Option<String> {
        let place = &auth[kind];
        let listed = place.as_array().and_then(|list| {
            let found = list.iter().find(|one| one["key"] == name)?;
            found["value"].as_str()
        });
        listed.or(place[name].as_str()).map(str::to_string)
    };
    match kind {
        // Any text will do: the value of a key is never taken over.
        "bearer" | "oauth2" => request.header("Authorization", "Bearer key", result),
        "basic" => request.header("Authorization", "Basic key", result),
        "apikey" => {
            let name = setting("key").unwrap_or_else(|| "X-Api-Key".into());
            let title = "api key";
            if setting("in").as_deref() == Some("query") {
                request
                    .query
                    .push(crate::source::QueryItem::secret(name, title));
            } else {
                request.headers.push(crate::source::Header::new(
                    name,
                    crate::source::HeaderValue::secret(title, ""),
                ));
            }
            result.note(super::kept_out(title));
        }
        "" | "noauth" => {}
        other => result.note(format!(
            "The service signs in with “{other}”, which is not possible here."
        )),
    }
}

fn body(body: &Json, context: &Context, request: &mut Request) {
    let pairs = |list: &Json| -> Vec<(String, Value)> {
        list.as_array()
            .into_iter()
            .flatten()
            .filter(|one| one["disabled"] != true)
            .filter_map(|one| {
                let key = one["key"].as_str()?.to_string();
                let value = context.whole(one["value"].as_str().unwrap_or_default());
                Some((key, value))
            })
            .collect()
    };
    match body["mode"].as_str().unwrap_or_default() {
        "raw" => {
            let raw = body["raw"].as_str().unwrap_or_default();
            // `{{id}}` without quotes is no JSON; with quotes it is.
            let json = serde_json::from_str::<Json>(raw)
                .or_else(|_| serde_json::from_str(&quoted_variables(raw)));
            if let Ok(json) = json {
                super::sent(request, context.value(&json));
            }
        }
        "urlencoded" => {
            request.body_kind = BodyKind::Form;
            super::sent(
                request,
                Value::Record(pairs(&body["urlencoded"]).into_iter().collect()),
            );
        }
        "formdata" => {
            request.body_kind = BodyKind::Multipart;
            let mut fields = pairs(&body["formdata"]);
            for one in body["formdata"].as_array().into_iter().flatten() {
                if one["type"] == "file" {
                    let name = one["key"].as_str().unwrap_or_default().to_string();
                    for (key, value) in &mut fields {
                        if *key == name {
                            *value = Value::formula(field_path("input", &name));
                        }
                    }
                    request.files.push(name);
                }
            }
            super::sent(request, Value::Record(fields.into_iter().collect()));
        }
        _ => {}
    }
}

/// Puts quotes around variables outside of texts.
fn quoted_variables(raw: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if inside => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            '"' => inside = !inside,
            '{' if !inside && chars.peek() == Some(&'{') => {
                chars.next();
                out.push_str("\"{{");
                while let Some(next) = chars.next() {
                    if next == '}' && chars.peek() == Some(&'}') {
                        chars.next();
                        break;
                    }
                    out.push(next);
                }
                out.push_str("}}\"");
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}
