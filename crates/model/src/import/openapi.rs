//! OpenAPI 3.0 and 3.1. A part this does not understand is passed over; the
//! rest is still of use.

use std::cell::Cell;

use serde_json::Value as Json;

use super::shape::{Property, Shape};
use super::{build, error, from_input, plain, ImportError, Imported, Request};
use crate::document::Value;
use crate::source::{BodyKind, Header, HeaderValue, Method, OAuth, QueryItem};

/// Schemas inside of schemas. They may contain themselves.
const DEPTH: usize = 6;
/// Fields read for one request. A schema with many fields of its own kind would
/// otherwise take for ever, although the description is small.
const FIELDS: usize = 5_000;
/// Services with more requests are read up to here.
const MOST: usize = 500;

pub(super) fn is_description(json: &Json) -> bool {
    json.get("openapi").is_some() || json.get("swagger").is_some()
}

pub(super) fn read(doc: &Json) -> Result<Imported, ImportError> {
    if doc.get("swagger").is_some() {
        return Err(error(
            "This description has the old format Swagger 2. Ask for one with OpenAPI 3, or \
             convert it at editor.swagger.io.",
        ));
    }
    let version = text(doc, "openapi");
    if !version.starts_with('3') {
        return Err(error("This is not an OpenAPI 3 description."));
    }
    let paths = doc
        .get("paths")
        .and_then(Json::as_object)
        .filter(|paths| !paths.is_empty())
        .ok_or_else(|| error("This description has no requests in it."))?;
    let mut result = Imported::default();
    let base = server(doc, &mut result);
    let mut requests = Vec::new();
    for (path, item) in paths {
        let item = resolved(doc, item);
        for (key, method) in [
            ("get", Method::Get),
            ("post", Method::Post),
            ("put", Method::Put),
            ("patch", Method::Patch),
            ("delete", Method::Delete),
        ] {
            let Some(operation) = item.get(key).filter(|_| requests.len() < MOST) else {
                continue;
            };
            requests.push(request(
                doc,
                &base,
                path,
                item,
                operation,
                method,
                &mut result,
            ));
        }
    }
    if requests.len() == MOST {
        result.note(format!("Only the first {MOST} requests were read."));
    }
    let title = text(&doc["info"], "title");
    build(&title, requests, &mut result)?;
    Ok(result)
}

fn text(json: &Json, key: &str) -> String {
    json.get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Follows `$ref` inside the document.
fn resolved<'a>(doc: &'a Json, mut json: &'a Json) -> &'a Json {
    for _ in 0..DEPTH {
        let Some(place) = json.get("$ref").and_then(Json::as_str) else {
            return json;
        };
        let Some(found) = place.strip_prefix('#').and_then(|place| doc.pointer(place)) else {
            return &Json::Null;
        };
        json = found;
    }
    &Json::Null
}

fn server(doc: &Json, result: &mut Imported) -> String {
    let servers = doc.get("servers").and_then(Json::as_array);
    let first = servers.and_then(|servers| {
        let secure = servers
            .iter()
            .find(|server| text(server, "url").starts_with("https://"));
        secure.or(servers.first())
    });
    let mut url = first.map(|server| text(server, "url")).unwrap_or_default();
    let variables = first.and_then(|server| server.get("variables")?.as_object());
    for (name, variable) in variables.into_iter().flatten() {
        url = url.replace(&format!("{{{name}}}"), &text(variable, "default"));
    }
    if url.contains(['{', '}']) {
        url = String::new();
    }
    let url = url.trim_end_matches('/').to_string();
    if !url.contains("://") {
        result.note(
            "The description does not say where the service is. Enter its address in the settings \
             of the data.",
        );
    }
    url
}

#[allow(clippy::too_many_arguments)]
fn request(
    doc: &Json,
    base: &str,
    path: &str,
    item: &Json,
    operation: &Json,
    method: Method,
    result: &mut Imported,
) -> Request {
    let mut address = String::from(base);
    let mut rest = path;
    while let Some((before, after)) = rest.split_once('{') {
        address.push_str(before);
        let Some((name, after)) = after.split_once('}') else {
            rest = "";
            break;
        };
        address.push_str(&from_input(name));
        rest = after;
    }
    address.push_str(rest);
    let name = match text(operation, "summary") {
        summary if !summary.trim().is_empty() && summary.chars().count() <= 60 => summary,
        _ => super::titled(&text(operation, "operationId")),
    };
    let mut request = Request::new(&name, method, &address);

    // What an operation says goes before what its path says.
    let mut parameters: Vec<&Json> = Vec::new();
    for place in [operation, item] {
        let list = place.get("parameters").and_then(Json::as_array);
        for parameter in list.into_iter().flatten() {
            let parameter = resolved(doc, parameter);
            let same = |other: &&Json| {
                text(other, "name") == text(parameter, "name")
                    && text(other, "in") == text(parameter, "in")
            };
            if !parameters.iter().any(same) {
                parameters.push(parameter);
            }
        }
    }
    for parameter in parameters {
        let name = text(parameter, "name");
        if name.is_empty() {
            continue;
        }
        let schema = resolved(doc, &parameter["schema"]);
        let start = schema.get("default").map(literal).unwrap_or_default();
        let required = parameter["required"] == true;
        match text(parameter, "in").as_str() {
            "query" => {
                if required && start.is_empty() && method == Method::Get {
                    result.note(format!(
                        "“{}” needs a value for “{name}”. Enter one in its query.",
                        request.name
                    ));
                }
                let value = if start.is_empty() {
                    Value::formula(crate::formula::field_path("input", &name))
                } else {
                    start
                };
                request.query_item(&name, value, result);
            }
            "header" if required => {
                let start = start.to_text();
                request.header(&name, &start, result);
            }
            _ => {}
        }
    }
    security(doc, operation, &mut request, result);
    body(doc, operation, &mut request);
    request.answer = answer(doc, operation, &mut request.sample);
    request
}

/// A value of the description, never a formula.
fn literal(json: &Json) -> Value {
    fn safe(value: Value) -> Value {
        match value {
            Value::Text(text) => Value::Text(plain(&text)),
            Value::List(items) => Value::List(items.into_iter().map(safe).collect()),
            Value::Record(fields) => {
                Value::Record(fields.into_iter().map(|(k, v)| (k, safe(v))).collect())
            }
            value => value,
        }
    }
    safe(Value::from_json(json.clone()))
}

/// How the service wants to know who asks: the first way that can be used.
fn security(doc: &Json, operation: &Json, request: &mut Request, result: &mut Imported) {
    let wanted = operation.get("security").or(doc.get("security"));
    let ways = wanted.and_then(Json::as_array);
    let names = ways
        .into_iter()
        .flatten()
        .filter_map(Json::as_object)
        .flat_map(|way| way.keys());
    for name in names {
        let scheme = resolved(doc, &doc["components"]["securitySchemes"][name.as_str()]);
        let scheme_name = text(scheme, "scheme").to_lowercase();
        match (text(scheme, "type").as_str(), scheme_name.as_str()) {
            ("apiKey", _) => {
                let place = text(scheme, "name");
                let secret = "api key";
                match text(scheme, "in").as_str() {
                    "header" => request
                        .headers
                        .push(Header::new(place, HeaderValue::secret(secret, ""))),
                    "query" => request.query.push(QueryItem::secret(place, secret)),
                    _ => continue,
                }
            }
            ("http", "bearer") => request.headers.push(Header::new(
                "Authorization",
                HeaderValue::secret("access token", "Bearer "),
            )),
            ("http", "basic") => {
                result.note(
                    "The service wants a user and a password together: “user:password”, written \
                     in Base64. The application asks for that text.",
                );
                request.headers.push(Header::new(
                    "Authorization",
                    HeaderValue::secret("user and password in Base64", "Basic "),
                ));
            }
            ("oauth2", _) => {
                let flow = &scheme["flows"]["authorizationCode"];
                if !flow.is_object() {
                    continue;
                }
                if result.oauth.is_none() {
                    let mut oauth = OAuth::new(
                        text(flow, "authorizationUrl"),
                        text(flow, "tokenUrl"),
                        String::new(),
                    );
                    let scopes = flow["scopes"].as_object();
                    let scopes: Vec<&str> = scopes
                        .into_iter()
                        .flatten()
                        .map(|(k, _)| k.as_str())
                        .collect();
                    oauth.scopes = scopes.join(" ");
                    result.oauth = Some(oauth);
                    result.note(
                        "People sign in to this service in the browser. Set up signing in, and \
                         enter the client id the service gave you.",
                    );
                }
            }
            _ => continue,
        }
        return;
    }
}

fn body(doc: &Json, operation: &Json, request: &mut Request) {
    let content = &resolved(doc, &operation["requestBody"])["content"];
    let Some(kinds) = content.as_object() else {
        return;
    };
    let find = |wanted: &str| {
        let mut kinds = kinds.iter();
        kinds.find(|(kind, _)| {
            let kind = kind.split(';').next().unwrap_or_default().trim();
            kind == wanted || (wanted == "application/json" && kind.ends_with("+json"))
        })
    };
    let found = [
        ("application/json", BodyKind::Json),
        ("multipart/form-data", BodyKind::Multipart),
        ("application/x-www-form-urlencoded", BodyKind::Form),
    ]
    .into_iter()
    .find_map(|(wanted, kind)| Some((find(wanted)?.1, kind)));
    let Some((content, kind)) = found else {
        return;
    };
    request.body_kind = kind;
    let schema = &content["schema"];
    let Shape::Record(mut fields) = shape(doc, schema, DEPTH, &Cell::new(FIELDS)) else {
        request.body = Value::formula("input");
        return;
    };
    fields.retain(|field| !field.automatic);
    if kind == BodyKind::Multipart {
        let properties = &resolved(doc, schema)["properties"];
        request.files = fields
            .iter()
            .filter(|field| {
                let property = resolved(doc, &properties[field.name.as_str()]);
                let is_file = |one: &Json| {
                    text(one, "format") == "binary" || one.get("contentMediaType").is_some()
                };
                is_file(property) || is_file(resolved(doc, &property["items"]))
            })
            .map(|field| field.name.clone())
            .collect();
    }
    // The fields are written out where no record is sent as it is.
    request.body = Value::Record(
        fields
            .iter()
            .map(|field| {
                let path = crate::formula::field_path("input", &field.name);
                (field.name.clone(), Value::formula(path))
            })
            .collect(),
    );
    request.sends = Some(Shape::Record(fields));
}

fn answer(doc: &Json, operation: &Json, sample: &mut Value) -> Option<Shape> {
    let responses = operation.get("responses")?.as_object()?;
    let good = responses
        .iter()
        .find(|(status, _)| status.starts_with('2'))
        .or_else(|| responses.iter().find(|(status, _)| *status == "default"))?;
    let content = resolved(doc, good.1).get("content")?.as_object()?;
    let (_, content) = content.iter().find(|(kind, _)| {
        let kind = kind.split(';').next().unwrap_or_default().trim();
        kind == "application/json" || kind == "*/*" || kind.ends_with("+json")
    })?;
    let named = content.get("examples").and_then(Json::as_object);
    let example = content.get("example").or_else(|| {
        let first = named?.values().next()?;
        resolved(doc, first).get("value")
    });
    let schema = shape(doc, &content["schema"], DEPTH, &Cell::new(FIELDS));
    if let Some(example) = example {
        *sample = Value::from_json(example.clone());
        if schema == Shape::Unknown {
            return Some(Shape::of(sample));
        }
    }
    (schema != Shape::Unknown).then_some(schema)
}

/// `room` is how many more fields may be read.
fn shape(doc: &Json, schema: &Json, depth: usize, room: &Cell<usize>) -> Shape {
    if depth == 0 || room.get() == 0 {
        return Shape::Unknown;
    }
    room.set(room.get() - 1);
    let schema = resolved(doc, schema);
    let mut found = Shape::Unknown;
    for part in schema["allOf"].as_array().into_iter().flatten() {
        found = found.or(shape(doc, part, depth - 1, room));
    }
    for key in ["oneOf", "anyOf"] {
        // One of several: the first that says something.
        let ways = schema[key].as_array().into_iter().flatten();
        let first = ways
            .map(|part| shape(doc, part, depth - 1, room))
            .find(|part| *part != Shape::Unknown);
        found = found.or(first.unwrap_or(Shape::Unknown));
    }
    let kind = match &schema["type"] {
        Json::String(kind) => kind.as_str(),
        // Since 3.1 a list, for example with "null".
        Json::Array(kinds) => kinds
            .iter()
            .filter_map(Json::as_str)
            .find(|kind| *kind != "null")
            .unwrap_or_default(),
        _ => "",
    };
    let own = match kind {
        "string" => match text(schema, "format").as_str() {
            "date" => Shape::Day,
            "date-time" => Shape::Moment,
            _ => Shape::Text,
        },
        "number" | "integer" => Shape::Number,
        "boolean" => Shape::YesNo,
        "array" => Shape::List(Box::new(shape(doc, &schema["items"], depth - 1, room))),
        _ if schema["properties"].is_object() || kind == "object" => {
            let required: Vec<&str> = schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Json::as_str)
                .collect();
            let properties = schema["properties"].as_object();
            Shape::Record(
                properties
                    .into_iter()
                    .flatten()
                    // Only sent, for example a new password.
                    .filter(|(_, one)| resolved(doc, one)["writeOnly"] != true || depth == DEPTH)
                    .map(|(name, one)| Property {
                        name: name.clone(),
                        shape: shape(doc, one, depth - 1, room),
                        required: required.contains(&name.as_str()),
                        automatic: resolved(doc, one)["readOnly"] == true,
                    })
                    .collect(),
            )
        }
        _ if schema["enum"].is_array() => Shape::Text,
        _ => Shape::Unknown,
    };
    found.or(own)
}
