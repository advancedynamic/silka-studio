//! Projects and descriptions from somebody else, damaged on purpose. They may
//! be refused, but they may not stop the program.

use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};
use studio_model::formula::{parse, parse_template, suggest};
use studio_model::sql::{self, DatabaseEngine};
use studio_model::{check, import, store, templates, Editor, Project};

/// Small repeatable "random" numbers (xorshift).
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }
}

fn odd(dice: &mut Dice) -> Json {
    let texts = [
        "",
        " ",
        "{",
        "}",
        "{{",
        "{a",
        "{a.}",
        "ä{ü}",
        "\u{0}",
        "\u{202e}abc",
        "🦀🦀",
        "../../x",
        "{sum(1,}",
        "-",
        "2026-02-31",
        "https://",
        "https://[",
        "é:é@é",
        "'\"`;--",
        "assets/../x",
        "$formula",
        "a\nb",
    ];
    match dice.roll(12) {
        0 => Json::Null,
        1 => json!(-1),
        2 => json!(1e308),
        3 => json!(u64::MAX),
        4 => json!([]),
        5 => json!({}),
        6 => json!([[[[]]], null, {"": ""}]),
        7 => json!({"$formula": texts[dice.roll(texts.len())]}),
        8 => json!(true),
        9 => json!("ß".repeat(300)),
        _ => json!(texts[dice.roll(texts.len())]),
    }
}

/// Puts something wrong somewhere in the document.
fn damage(json: &mut Json, dice: &mut Dice) {
    let stop = dice.roll(7) == 0;
    match json {
        Json::Array(items) if !items.is_empty() && !stop => {
            let at = dice.roll(items.len());
            if dice.roll(12) == 0 {
                let again = items[at].clone();
                items.push(again);
            } else {
                damage(&mut items[at], dice);
            }
        }
        Json::Object(fields) if !fields.is_empty() && !stop => {
            let at = dice.roll(fields.len());
            let key = fields.keys().nth(at).unwrap().clone();
            if dice.roll(12) == 0 {
                fields.remove(&key);
            } else {
                damage(&mut fields[&key], dice);
            }
        }
        other => *other = odd(dice),
    }
}

fn text_of(value: &Json) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

#[test]
fn a_damaged_project_is_refused_or_works_and_never_crashes() {
    let mut dice = Dice(0x5EED);
    let mut opened = 0;
    for template in ["form", "dashboard", "admin"] {
        let project = templates::template(template).unwrap().project("Test");
        let files = store::to_files(&project).unwrap();
        for _ in 0..1500 {
            let mut damaged = files.clone();
            for _ in 0..=dice.roll(3) {
                let at = dice.roll(damaged.len());
                let bytes = damaged.values_mut().nth(at).unwrap();
                let mut json: Json = serde_json::from_slice(bytes).unwrap();
                damage(&mut json, &mut dice);
                *bytes = text_of(&json);
            }
            let Ok(project) = store::from_files(&damaged) else {
                continue;
            };
            opened += 1;
            for problem in check(&project) {
                assert!(!problem.message.is_empty());
            }
            let again = store::to_files(&project).expect("what opens can be saved");
            assert_eq!(store::from_files(&again).unwrap(), project);
            Editor::new(project);
        }
    }
    assert!(opened > 200, "only {opened} still opened");
}

fn description() -> Json {
    json!({
        "openapi": "3.0.0",
        "info": {"title": "Shop"},
        "servers": [{"url": "https://{at}.example.com", "variables": {"at": {"default": "a"}}}],
        "security": [{"key": []}],
        "paths": {
            "/customers/{id}": {
                "get": {
                    "operationId": "getCustomer",
                    "parameters": [{"name": "id", "in": "path", "schema": {"type": "string"}}],
                    "responses": {"200": {"content": {"application/json": {
                        "schema": {"type": "array", "items": {"$ref": "#/components/schemas/C"}},
                        "example": [{"id": 1, "name": "{secrets.key}"}]
                    }}}}
                },
                "post": {
                    "requestBody": {"content": {"application/json": {
                        "schema": {"$ref": "#/components/schemas/C"}}}},
                    "responses": {"201": {}}
                }
            }
        },
        "components": {
            "schemas": {"C": {"type": "object", "properties": {
                "id": {"type": "integer", "readOnly": true},
                "born": {"type": "string", "format": "date"},
                "friends": {"type": "array", "items": {"$ref": "#/components/schemas/C"}}
            }}},
            "securitySchemes": {"key": {"type": "apiKey", "in": "query", "name": "k"}}
        }
    })
}

fn collection() -> Json {
    json!({
        "info": {"name": "Shop",
            "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
        "variable": [{"key": "base", "value": "https://example.com"}],
        "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "canary"}]},
        "item": [{"name": "Folder", "item": [{
            "name": "List",
            "request": {"method": "GET", "url": {"raw": "{{base}}/rows?a=1",
                "host": ["{{base}}"], "path": ["rows"], "query": [{"key": "a", "value": "1"}]},
                "header": [{"key": "X", "value": "{{x}}"}]},
            "response": [{"body": "[{\"id\":1}]"}]
        }]}]
    })
}

#[test]
fn damaged_descriptions_of_services_never_crash() {
    let mut dice = Dice(0xBAD);
    let mut read = 0;
    for start in [
        description(),
        collection(),
        json!([{"id": 1, "of": {"a": [1, null]}}]),
    ] {
        import::import(&start.to_string()).unwrap();
        for _ in 0..1500 {
            let mut json = start.clone();
            for _ in 0..=dice.roll(3) {
                damage(&mut json, &mut dice);
            }
            read += usize::from(import::import(&json.to_string()).is_ok());
        }
    }
    assert!(read > 500, "only {read} were read");
}

/// Cuts and changes in the middle of texts, also inside a letter of more than
/// one byte.
#[test]
fn damaged_texts_never_crash() {
    let mut dice = Dice(77);
    let texts = [
        "curl -X POST 'https://é.example.com/a?b=ü' -H \"K: v\" -u a:b -d '{\"a\": \"ß\"}' \\\n -F x=@y",
        "sum(filter(rows, item.größe > 3 and not item.b), \"a{b}\") & 'ä' + if(1 = 2, -3, null)",
        "Hello {user.name}, {format(now(), \"dd.MM.yyyy\")} 🦀 {{x}}",
        "select a, 'ö' from t where b = :name and c = $1 -- ü\n /* é */ limit 3;",
        "openapi: 3.0.0\npaths:\n  /a: &a\n    get: {responses: {200: *a}}\n",
        "postgres://user:pä@host:99999/db?sslmode=x",
    ];
    for text in texts {
        let letters: Vec<char> = text.chars().collect();
        for _ in 0..2000 {
            let mut letters = letters.clone();
            for _ in 0..=dice.roll(4) {
                let at = dice.roll(letters.len());
                match dice.roll(3) {
                    0 => {
                        letters.truncate(at.max(1));
                    }
                    1 => {
                        letters.remove(at);
                        letters.push('é');
                    }
                    _ => letters[at] = ['{', '\'', '"', '\\', '🦀', '\n', ':', '/'][dice.roll(8)],
                }
            }
            let text: String = letters.iter().collect();
            drop(import::import(&text));
            drop(import::curl(&format!("curl {text}")));
            drop(import::open_api(&text));
            drop(parse(&text));
            drop(parse_template(&text));
            drop(suggest(&text, text.len(), &[]));
            for engine in [
                DatabaseEngine::Postgres,
                DatabaseEngine::MySql,
                DatabaseEngine::SqlServer,
            ] {
                drop(sql::sql_parts(engine, &text));
                sql::changes_data(engine, &text);
            }
        }
    }
}

/// Every schema has forty fields of its own kind, so each step inwards takes
/// forty times as long.
#[test]
fn a_schema_that_contains_itself_many_times_is_read_quickly() {
    let one = json!({"$ref": "#/components/schemas/A"});
    let fields: serde_json::Map<String, Json> =
        (0..40).map(|n| (format!("f{n}"), one.clone())).collect();
    for schema in [
        json!({"type": "object", "properties": fields}),
        json!({"allOf": vec![one.clone(); 40]}),
        json!({"anyOf": vec![one.clone(); 40]}),
    ] {
        let mut doc = description();
        doc["components"]["schemas"] = json!({"A": schema});
        doc["paths"]["/customers/{id}"]["get"]["responses"]["200"]["content"]["application/json"]
            ["schema"] = json!({"type": "array", "items": one.clone()});
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let start = Instant::now();
            drop(import::import(&doc.to_string()));
            let _ = send.send(start.elapsed());
        });
        let took = receive.recv_timeout(Duration::from_secs(10));
        assert!(took.is_ok(), "still reading after ten seconds");
    }
}

/// Each line repeats the one before nine times: a few hundred bytes become
/// gigabytes.
#[test]
fn a_description_that_repeats_itself_does_not_fill_the_memory() {
    let mut text = String::from("openapi: 3.0.0\na: &a [x, x, x, x, x, x, x, x, x]\n");
    for (own, before) in ('b'..='j').zip('a'..) {
        let again = vec![format!("*{before}"); 9].join(", ");
        text.push_str(&format!("{own}: &{own} [{again}]\n"));
    }
    let start = Instant::now();
    assert!(import::open_api(&text).is_err());
    assert!(start.elapsed() < Duration::from_secs(10));
}

/// Folders in folders, much deeper than anybody makes them.
#[test]
fn deep_nesting_is_refused() {
    let deep = |open: &str, close: &str, inner: &str| {
        format!("{}{inner}{}", open.repeat(50_000), close.repeat(50_000))
    };
    assert!(import::import(&deep("[", "]", "1")).is_err());
    assert!(import::import(&deep("{\"item\":[", "]}", "")).is_err());
    assert!(import::open_api(&format!("openapi: {}", deep("[", "]", "1"))).is_err());
    assert!(parse(&deep("(", ")", "1")).is_err());
    let mut files = store::to_files(&Project::new("Test")).unwrap();
    let page = format!(
        "{{\"id\":\"home\",\"name\":\"Home\",\"root\":{}}}",
        deep("{\"id\":\"a\",\"kind\":\"column\",\"children\":[", "]}", "")
    );
    files.insert("pages/home.json".into(), page.into_bytes());
    assert!(store::from_files(&files).is_err());
}
