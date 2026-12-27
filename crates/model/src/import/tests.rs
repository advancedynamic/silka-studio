use super::*;
use crate::formula::Scope;

/// Resolves nothing: to see which texts are formulas.
struct Nothing;

impl Scope for Nothing {
    fn get(&self, _: &str) -> Option<Value> {
        None
    }
}

fn rest(source: &DataSource) -> &RestSource {
    match &source.kind {
        SourceKind::Rest(rest) => rest,
        other => panic!("{other:?}"),
    }
}

fn operation(source: &DataSource, purpose: Purpose) -> &Operation {
    rest(source).operation_for(purpose).unwrap()
}

/// Whatever is imported must be free of mistakes and of secrets.
fn checked(result: &Imported) {
    let mut project = crate::templates::blank("Test");
    project.sources.clone_from(&result.sources);
    let errors: Vec<_> = crate::check::check(&project)
        .into_iter()
        .filter(|problem| problem.severity == crate::check::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
}

const SHOP: &str = r##"
openapi: 3.0.3
info: {title: Shop, version: "1"}
servers:
  - url: http://{region}.shop.example/api/v2
    variables: {region: {default: eu}}
  - url: https://api.shop.example/api/v2/
security: [{key: []}]
paths:
  /customers:
    parameters:
      - {name: tenant, in: query, schema: {type: string, default: "a{b"}}
    get:
      summary: List customers
      parameters:
        - $ref: '#/components/parameters/Page'
        - {name: per_page, in: query, schema: {type: integer, default: 25}}
        - {name: q, in: query, schema: {type: string}}
      responses:
        200:
          description: ok
          content:
            application/json:
              schema:
                type: object
                properties:
                  errors: {type: array, items: {type: object}}
                  data: {type: array, items: {$ref: '#/components/schemas/Customer'}}
    post:
      operationId: createCustomer
      requestBody: {$ref: '#/components/requestBodies/Customer'}
      responses: {201: {description: ok}}
  /customers/{customerId}:
    get: {summary: One customer, responses: {200: {description: ok, content: {application/json: {schema: {$ref: '#/components/schemas/Customer'}}}}}}
    put: {summary: Replace, responses: {200: {description: ok}}}
    patch: {summary: Change, responses: {200: {description: ok}}}
    delete: {summary: Remove, responses: {204: {description: ok}}}
  /customers/{customerId}/orders:
    get:
      summary: Orders
      responses:
        200:
          description: ok
          content: {application/json: {schema: {type: array, items: {$ref: '#/components/schemas/Order'}}}}
  /customers/{customerId}/picture:
    post:
      summary: Upload a picture
      requestBody:
        content:
          multipart/form-data:
            schema:
              type: object
              properties: {file: {type: string, format: binary}, title: {type: string}}
      responses: {200: {description: ok}}
components:
  securitySchemes:
    key: {type: apiKey, in: header, name: X-Api-Key}
  parameters:
    Page: {name: page, in: query, schema: {type: integer}}
  requestBodies:
    Customer: {content: {application/json: {schema: {$ref: '#/components/schemas/Customer'}}}}
  schemas:
    Base:
      type: object
      properties: {id: {type: integer, readOnly: true}, created_at: {type: string, format: date-time, readOnly: true}}
    Customer:
      allOf:
        - $ref: '#/components/schemas/Base'
        - type: object
          required: [name]
          properties:
            name: {type: string}
            birthday: {type: [string, "null"], format: date}
            active: {type: boolean}
            parent: {$ref: '#/components/schemas/Customer'}
    Order: {type: object, properties: {id: {type: integer}, total: {type: number}}}
"##;

#[test]
fn a_description_in_yaml() {
    let result = import(SHOP).unwrap();
    checked(&result);
    let names: Vec<&str> = result.sources.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["customers", "orders"]);
    let customers = &result.sources[0];
    let service = rest(customers);
    assert_eq!(service.base_url, "https://api.shop.example/api/v2");
    assert_eq!(
        service.headers,
        [Header::new("X-Api-Key", HeaderValue::secret("api key", ""))]
    );
    let list = operation(customers, Purpose::List);
    assert_eq!(
        (list.path.as_str(), list.rows_path.as_str()),
        ("/customers", "data")
    );
    assert_eq!(list.pagination, Pagination::page("page", "per_page", 25));
    // A text with a brace is a text, and a search waits for a value.
    assert_eq!(
        list.query,
        [
            QueryItem::new("q", Value::Empty),
            QueryItem::new("tenant", "a{{b")
        ]
    );
    assert_eq!(customers.key_field, "id");
    let field = |name: &str| customers.fields.iter().find(|f| f.name == name).unwrap();
    assert!(field("name").required && !field("active").required);
    assert_eq!(field("birthday").kind, VariableKind::Date);
    assert!(field("created_at").automatic && field("created_at").with_time);
    assert_eq!(field("parent").kind, VariableKind::Record);

    let create = operation(customers, Purpose::Create);
    assert_eq!(
        (create.name.as_str(), &create.body),
        ("Create customer", &Value::Empty)
    );
    let update = operation(customers, Purpose::Update);
    assert_eq!(
        (update.name.as_str(), update.path.as_str()),
        ("Change", "/customers/{input.id}")
    );
    assert_eq!(
        operation(customers, Purpose::Delete).path,
        "/customers/{input.id}"
    );
    let upload = service.operation("Upload a picture").unwrap();
    assert_eq!(upload.purpose, Purpose::Other);
    assert_eq!(upload.path, "/customers/{input.customerId}/picture");
    assert_eq!(
        (upload.body_kind, upload.files.as_slice()),
        (BodyKind::Multipart, &["file".to_string()][..])
    );

    let orders = &result.sources[1];
    assert_eq!(
        operation(orders, Purpose::List).path,
        "/customers/{input.customerId}/orders"
    );
    assert!(result
        .notes
        .iter()
        .any(|note| note.contains("needs a value in its path")));
}

#[test]
fn descriptions_that_cannot_be_used() {
    for (text, wanted) in [
        ("swagger: \"2.0\"\npaths: {}", "Swagger 2"),
        ("openapi: 3.0.0\npaths: {}", "no requests"),
        ("openapi: 3.0.0\npaths: [", "in line"),
        ("{\"openapi\": \"3.0.0\",", "line 1"),
        ("", "nothing to read"),
        ("hello", "Paste"),
        ("{\"a\": 1}", "no list of records"),
        ("curl", "no address"),
        ("curl 'https://a", "closing quote"),
        ("curl -I https://a.example", "HEAD"),
        ("curl https://ana:pw@a.example/x", "user name"),
    ] {
        let why = import(text).unwrap_err().0;
        assert!(why.contains(wanted), "{text}: {why}");
    }
    // Something that repeats itself without an end stops early.
    let mut bomb = String::from("openapi: 3.0.0\na0: &a0 [x, x, x, x, x, x, x, x, x]\n");
    for at in 1..12 {
        let before = format!("*a{}, ", at - 1).repeat(9);
        bomb.push_str(&format!("a{at}: &a{at} [{before}]\n"));
    }
    assert!(import(&bomb).is_err());
}

#[test]
fn signing_in_from_a_description() {
    let text = r#"{"openapi": "3.1.0", "paths": {"/me": {"get": {"responses": {}}}},
        "security": [{"login": ["read"]}],
        "components": {"securitySchemes": {"login": {"type": "oauth2", "flows": {"authorizationCode": {
            "authorizationUrl": "https://login.example/a", "tokenUrl": "https://login.example/t",
            "scopes": {"read": "Read", "write": "Write"}}}}}}}"#;
    let result = import(text).unwrap();
    let oauth = result.oauth.unwrap();
    assert_eq!(oauth.authorize_url, "https://login.example/a");
    assert_eq!(oauth.scopes, "read write");
    assert!(result.notes.iter().any(|note| note.contains("address")));
}

#[test]
fn a_command_of_a_documentation() {
    let result = import(
        "$ curl -sSL 'https://api.example.com/v1/people?limit=20&offset=0&api_key=abc123&city=K%C3%B6ln' \\\n  \
         -H 'Authorization: Bearer eyJhbGciOiJI.x' -H \"Accept: application/json\" --compressed \\\n  \
         -H 'X-Tenant: {7}' -b 'session=1' | jq .",
    )
    .unwrap();
    checked(&result);
    let people = &result.sources[0];
    assert_eq!(people.name, "people");
    let service = rest(people);
    assert_eq!(service.base_url, "https://api.example.com/v1");
    assert_eq!(
        service.headers,
        [
            Header::new(
                "Authorization",
                HeaderValue::secret("access token", "Bearer ")
            ),
            Header::new("X-Tenant", HeaderValue::text("{{7}}")),
        ]
    );
    let list = operation(people, Purpose::List);
    assert_eq!(list.pagination, Pagination::offset("offset", "limit", 20));
    assert_eq!(
        list.query,
        [
            QueryItem::secret("api_key", "api key"),
            QueryItem::new("city", "Köln")
        ]
    );
    // Neither the keys nor the cookies are anywhere in it.
    let all = format!("{result:?}");
    for secret in ["abc123", "eyJ", "session=1"] {
        assert!(!all.contains(secret), "{secret} in {all}");
    }
    assert_eq!(result.notes.len(), 3, "{:?}", result.notes);
}

#[test]
fn commands_that_send_something() {
    let one = |text: &str| {
        let result = import(text).unwrap();
        checked(&result);
        let source = result.sources[0].clone();
        let operation = rest(&source).operations[0].clone();
        (source, operation)
    };
    let (source, create) = one(
        r#"curl https://a.example/customers -d '{"name": "It'\''s", "born": "2000-01-31", "age": 3}' -H 'Content-Type: application/json'"#,
    );
    assert_eq!(
        (create.method, create.purpose),
        (Method::Post, Purpose::Create)
    );
    // The record itself is what is sent.
    assert_eq!(create.body, Value::Empty);
    let kinds: Vec<_> = source
        .fields
        .iter()
        .map(|field| (field.name.as_str(), field.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("age", VariableKind::Number),
            ("born", VariableKind::Date),
            ("name", VariableKind::Text)
        ]
    );
    let (_, wrapped) =
        one(r#"curl https://a.example/customers --json '{"customer": {"name": "A"}}'"#);
    assert_eq!(
        wrapped.body,
        Value::record([("customer", Value::formula("input"))])
    );
    let (_, login) = one("curl https://a.example/login -d 'user=ana&password=pa%20ss'");
    assert_eq!(
        (login.purpose, login.body_kind),
        (Purpose::Other, BodyKind::Form)
    );
    assert_eq!(
        login.body,
        Value::record([
            ("user", Value::formula("input.user")),
            ("password", Value::formula("input.password"))
        ])
    );
    let (_, upload) = one("curl -X PUT -F file=@photo.png -F 'title={x}' https://a.example/files");
    assert_eq!(upload.files, ["file"]);
    assert_eq!(
        upload.body,
        Value::record([
            ("file", Value::formula("input.file")),
            ("title", Value::text("{{x}}"))
        ])
    );
    let (_, delete) = one("curl -XDELETE https://a.example/customers/7");
    assert_eq!(delete.method, Method::Delete);
    // The way a browser on Windows copies a request.
    let (_, windows) = one(
        "curl ^\"https://a.example/notes^\" ^\r\n  -H ^\"content-type: application/json^\" ^\r\n  --data-raw ^\"^{^\\^\"text^\\^\":^\\^\"a^\\^\"^}^\"",
    );
    assert_eq!(windows.path, "/notes");
    assert_eq!(windows.purpose, Purpose::Create);
}

#[test]
fn a_postman_collection() {
    let text = r#"{
      "info": {"name": "Shop", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
      "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "very-secret-1"}]},
      "variable": [{"key": "host", "value": "https://api.example.com/v1"}, {"key": "apiToken", "value": "very-secret-2"}],
      "item": [{"name": "Products", "item": [
        {"name": "All products", "request": {"method": "GET", "url": {
            "raw": "{{host}}/products?sort=name&old=1",
            "query": [{"key": "sort", "value": "name"}, {"key": "old", "value": "1", "disabled": true}]}},
         "response": [{"code": 200, "body": "{\"result\": {\"products\": [{\"sku\": \"a\", \"price\": 2.5, \"api_token\": \"x\"}]}}"}]},
        {"name": "New product", "request": {"method": "POST", "url": "{{host}}/products",
            "body": {"mode": "raw", "raw": "{\"sku\": \"{{$guid}}\", \"price\": {{price}}, \"price2\": 1}"}}},
        {"name": "Change product", "request": {"method": "PUT", "url": {"raw": "{{host}}/products/:sku"}}},
        {"name": "Ping", "request": {"method": "HEAD", "url": "{{host}}/ping"}}
      ]}]}"#;
    let result = import(text).unwrap();
    checked(&result);
    assert_eq!(result.sources.len(), 1);
    let products = &result.sources[0];
    assert_eq!(products.name, "products");
    assert_eq!(products.key_field, "sku");
    let list = operation(products, Purpose::List);
    assert_eq!(
        (list.name.as_str(), list.rows_path.as_str()),
        ("All products", "result.products")
    );
    assert_eq!(list.query, [QueryItem::new("sort", "name")]);
    assert_eq!(
        operation(products, Purpose::Update).path,
        "/products/{input.sku}"
    );
    assert_eq!(operation(products, Purpose::Create).body, Value::Empty);
    assert_eq!(rest(products).base_url, "https://api.example.com/v1");
    let row = &products.sample_rows[0];
    assert_eq!(row.get("price"), Some(&Value::Number(2.5)));
    assert!(!row.contains_key("api_token"));
    assert!(!format!("{result:?}").contains("very-secret"));
    assert!(result.notes.iter().any(|note| note.contains("Ping")));
}

#[test]
fn a_pasted_answer() {
    let text = r#"{"meta": {"next": null}, "data": {"items": [
        {"uuid": "a", "name": "{user.name}", "at": "2026-01-01T10:00:00Z", "tags": [], "big": 9007199254740993},
        {"uuid": "b", "name": null, "extra": true}]}}"#;
    let result = answer(text, "https://api.example.com/v1/things").unwrap();
    checked(&result);
    let things = &result.sources[0];
    assert_eq!(
        (things.name.as_str(), things.key_field.as_str()),
        ("things", "uuid")
    );
    assert_eq!(operation(things, Purpose::List).rows_path, "data.items");
    let names: Vec<&str> = things
        .fields
        .iter()
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(names, ["at", "big", "name", "tags", "extra"]);
    // What comes from outside is a text, whatever it looks like.
    let name = &things.sample_rows[0]["name"];
    assert_eq!(
        crate::formula::resolve(name, &Nothing).unwrap(),
        Value::text("{user.name}")
    );

    let result = import("[{\"id\": 1}]").unwrap();
    assert_eq!(result.sources[0].name, "records");
    assert!(result.notes[0].contains("address"));
}

#[test]
fn names_stay_free() {
    let mut result = import(SHOP).unwrap();
    result.fit(&|name| name == "customers");
    let names: Vec<&str> = result.sources.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["customers_2", "orders"]);
}

#[test]
fn titles_of_fields() {
    for (name, title) in [
        ("first_name", "First name"),
        ("firstName", "First name"),
        ("ID", "ID"),
        ("address2Line", "Address2 line"),
        ("", ""),
    ] {
        assert_eq!(titled(name), title);
    }
}

#[test]
fn a_command_for_signing_in_asks_for_the_name_too() {
    let command = r#"curl https://shop.example.com/login -d '{"email":"a@example.com","password":"x","grant_type":"password"}'"#;
    let found = import(command).unwrap();
    let SourceKind::Rest(rest) = &found.sources[0].kind else {
        panic!()
    };
    let Value::Record(body) = &rest.operations[0].body else {
        panic!("{:?}", rest.operations[0].body)
    };
    assert_eq!(body["email"], Value::formula("input.email"));
    assert_eq!(body["password"], Value::formula("input.password"));
    assert_eq!(body["grant_type"], Value::text("password"));
    assert!(found.notes.iter().all(|note| !note.contains("different")));
}
