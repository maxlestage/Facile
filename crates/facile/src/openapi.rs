//! The documentation of the API: `api_docs(app "Tasks API")` serves an
//! OpenAPI 3.1 document built from the routes when the application is
//! loaded, and Swagger UI to read and try it in a browser.
//!
//! The routes of every `resource` are described with a JSON Schema of their
//! model (the types and the rules of its fields); the other routes appear
//! with their path parameters, and with what `describe(app ...)` says of them.

use facile_core::json::{escaped, to_json};
use facile_core::util::{field, name_of};
use rythme::value::Value;
use serde_json::{json, Map, Value as Json};

use crate::host::page::opt_text;
use crate::orm::model::{Kind, Model};
use crate::router::{Pattern, Segment};

/// The Swagger UI release the documentation page loads.
const SWAGGER: &str = "https://cdn.jsdelivr.net/npm/swagger-ui-dist@5.17.14";

/// A route Facile adds itself (the health check, the metrics).
pub struct Extra {
    pub path: String,
    pub summary: &'static str,
    pub responses: &'static [(u16, &'static str)],
}

pub struct Docs {
    /// Where the document is served (`/openapi.json`).
    pub path: String,
    /// Where Swagger UI is served (`/docs`), unless `docs: false`.
    pub ui_path: Option<String>,
    pub json: String,
    /// The page of Swagger UI, and the Content-Security-Policy that lets it load.
    pub page: String,
    pub policy: String,
}

impl Docs {
    /// The document of `app`, from the settings of `api_docs(app title options)`.
    pub fn new(app: &Value, settings: &Value, extras: &[Extra]) -> Result<Docs, String> {
        let title = opt_text(settings, "title").or_else(|| field(app, "name").map(|n| n.display())).unwrap_or_else(|| "API".into());
        let path = opt_text(settings, "path").unwrap_or_else(|| "/openapi.json".into());
        let ui_path = match field(settings, "docs") {
            Some(Value::Bool(false)) => None,
            _ => Some(opt_text(settings, "docs").filter(|d| d.starts_with('/')).unwrap_or_else(|| "/docs".into())),
        };
        let mut info = Map::new();
        info.insert("title".into(), json!(title));
        info.insert("version".into(), json!(opt_text(settings, "version").unwrap_or_else(|| "1.0.0".into())));
        if let Some(d) = opt_text(settings, "description") {
            info.insert("description".into(), json!(d));
        }
        let document = document(app, info, extras)?;
        let json = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
        let (page, policy) = swagger_page(&title, &path);
        Ok(Docs { path, ui_path, json, page, policy })
    }
}

/// `/users/:id/files/*path` as `/users/{id}/files/{path}`, and its parameters.
fn openapi_path(pattern: &Pattern) -> (String, Vec<String>) {
    let mut path = String::new();
    let mut params = Vec::new();
    for segment in &pattern.segments {
        path.push('/');
        match segment {
            Segment::Fixed(s) => path.push_str(s),
            Segment::Param(name) | Segment::Rest(name) => {
                path.push('{');
                path.push_str(name);
                path.push('}');
                params.push(name.clone());
            }
        }
    }
    if path.is_empty() {
        path.push('/');
    }
    (path, params)
}

fn kind_schema(kind: Kind) -> Map<String, Json> {
    let j = match kind {
        Kind::Text => json!({"type": "string"}),
        Kind::Int => json!({"type": "integer"}),
        Kind::Float => json!({"type": "number"}),
        Kind::Bool => json!({"type": "boolean"}),
        Kind::Date => json!({"type": "string", "format": "date"}),
        Kind::DateTime => json!({"type": "string", "format": "date-time"}),
        Kind::Time => json!({"type": "string", "format": "time"}),
        Kind::Uuid => json!({"type": "string", "format": "uuid"}),
        Kind::Binary => json!({"type": "string", "contentEncoding": "base64"}),
        // Any value.
        Kind::Json => json!({}),
    };
    match j {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

/// The JSON Schema of a model's rows: the types and the rules of its fields.
pub fn schema(m: &Model) -> Json {
    let number = |x: f64| if x.fract() == 0.0 { json!(x as i64) } else { json!(x) };
    let mut properties = Map::new();
    let mut required = Vec::new();
    match m.key {
        Kind::Int => properties.insert("id".into(), json!({"type": "integer", "readOnly": true})),
        // Made when a new row gives none.
        Kind::Uuid => properties.insert("id".into(), json!({"type": "string", "format": "uuid"})),
        // Given by the new row.
        _ => {
            required.push(json!("id"));
            properties.insert("id".into(), json!({"type": "string", "maxLength": 255}))
        }
    };
    for f in &m.fields {
        let mut p = kind_schema(f.kind);
        let (min, max) = if f.kind == Kind::Text { ("minLength", "maxLength") } else { ("minimum", "maximum") };
        if matches!(f.kind, Kind::Text | Kind::Int | Kind::Float) {
            if let Some(x) = f.min {
                p.insert(min.into(), number(x));
            }
            if let Some(x) = f.max {
                p.insert(max.into(), number(x));
            }
        }
        if f.email {
            p.insert("format".into(), json!("email"));
        }
        if !f.one_of.is_empty() {
            p.insert("enum".into(), Json::Array(f.one_of.iter().map(to_json).collect()));
        }
        if let Some(d) = &f.default {
            p.insert("default".into(), to_json(d));
        }
        if let Some((table, _)) = &f.refers {
            p.insert("description".into(), json!(format!("The id of a row of `{table}`")));
        } else if f.unique {
            p.insert("description".into(), json!("Unique"));
        }
        if f.required {
            // A default fills a required field that is not given.
            if f.default.is_none() {
                required.push(json!(f.name));
            }
        } else if f.default.is_none() {
            // Not given, it is empty.
            if let Some(t) = p.get("type").cloned() {
                p.insert("type".into(), json!([t, "null"]));
            }
        }
        properties.insert(f.name.clone(), Json::Object(p));
    }
    if m.timestamps {
        for stamp in ["created_at", "updated_at"] {
            properties.insert(stamp.into(), json!({"type": "string", "format": "date-time", "readOnly": true}));
        }
    }
    json!({"type": "object", "properties": properties, "required": required})
}

fn response(description: &str) -> Json {
    json!({"description": description})
}

fn json_content(schema: Json) -> Json {
    json!({"application/json": {"schema": schema}})
}

fn response_json(description: &str, schema: Json) -> Json {
    json!({"description": description, "content": json_content(schema)})
}

fn query(name: &str, description: &str, schema: Json) -> Json {
    json!({"name": name, "in": "query", "required": false, "description": description, "schema": schema})
}

/// What one of the six routes of `resource(app path model)` does, in a few words.
pub fn resource_summary(name: &str, action: &str) -> String {
    match action {
        "list" => format!("List the {name} rows"),
        "create" => format!("Create a row of {name}"),
        "show" => format!("Get a row of {name}"),
        "replace" => format!("Replace a row of {name}"),
        "update" => format!("Change some fields of a row of {name}"),
        _ => format!("Delete a row of {name}"),
    }
}

/// The description of one of the six routes of `resource(app path model)`.
fn resource_operation(m: &Model, action: &str) -> Map<String, Json> {
    let name = &m.table;
    let row = json!({"$ref": format!("#/components/schemas/{name}")});
    let invalid =
        json!({"type": "object", "properties": {"status": {"type": "integer"}, "error": {"type": "string"}, "fields": {"type": "object"}}});
    let mut op = Map::new();
    let mut responses = Map::new();
    let mut body = None;
    let summary = match action {
        "list" => {
            let mut params = vec![
                query("limit", "Rows to return (1000 at most without it)", json!({"type": "integer"})),
                query("offset", "Rows to skip", json!({"type": "integer"})),
                query("order", "The field to sort by; `-field` for descending", json!({"type": "string"})),
                query("q", "Searches the text fields", json!({"type": "string"})),
                query("page", "A page, from 1: the answer is then `{items page per_page total pages}`", json!({"type": "integer"})),
                query("per_page", "Rows per page, with `page` (20 without it)", json!({"type": "integer"})),
            ];
            for f in &m.fields {
                let mut s = kind_schema(f.kind);
                if s.is_empty() {
                    continue;
                }
                s.remove("format");
                params.push(query(&f.name, &format!("Only the rows with this `{}`", f.name), Json::Object(s)));
            }
            op.insert("parameters".into(), Json::Array(params));
            responses.insert("200".into(), response_json("The rows", json!({"type": "array", "items": row})));
            resource_summary(name, action)
        }
        "create" => {
            body = Some(row.clone());
            responses.insert("201".into(), response_json("The new row, with its id", row.clone()));
            responses.insert("400".into(), response("The body is not a JSON object"));
            responses.insert("422".into(), response_json("A rule of the fields is not met", invalid));
            resource_summary(name, action)
        }
        "show" => {
            responses.insert("200".into(), response_json("The row", row.clone()));
            responses.insert("404".into(), response("No such row"));
            resource_summary(name, action)
        }
        "replace" | "update" => {
            body = Some(if action == "replace" { row.clone() } else { json!({"type": "object"}) });
            responses.insert("200".into(), response_json("The row", row.clone()));
            responses.insert("404".into(), response("No such row"));
            responses.insert("422".into(), response_json("A rule of the fields is not met", invalid));
            resource_summary(name, action)
        }
        _ => {
            responses.insert("204".into(), response("Deleted"));
            responses.insert("404".into(), response("No such row"));
            resource_summary(name, action)
        }
    };
    op.insert("summary".into(), json!(summary));
    op.insert("tags".into(), json!([name]));
    if let Some(schema) = body {
        op.insert("requestBody".into(), json!({"required": true, "content": json_content(schema)}));
    }
    op.insert("responses".into(), Json::Object(responses));
    op
}

/// A model value given to `describe` (`body: tasks`, `returns: [tasks]`):
/// the reference to its schema, added to the document's.
fn model_schema(v: &Value, schemas: &mut Map<String, Json>) -> Option<Json> {
    match v {
        Value::List(l) if l.len() == 1 => Some(json!({"type": "array", "items": model_schema(l.get(0)?, schemas)?})),
        Value::Bool(true) => Some(json!({"type": "object"})),
        _ => {
            let m = Model::from_value(v).ok()?;
            let reference = json!({"$ref": format!("#/components/schemas/{}", m.table)});
            schemas.entry(m.table.clone()).or_insert_with(|| schema(&m));
            Some(reference)
        }
    }
}

/// Writes what `describe(app method path {...})` says over an operation.
fn describe(op: &mut Map<String, Json>, doc: &Value, schemas: &mut Map<String, Json>) {
    for (key, name) in [("summary", "summary"), ("description", "description"), ("operation_id", "operationId")] {
        if let Some(text) = opt_text(doc, key) {
            op.insert(name.into(), json!(text));
        }
    }
    match field(doc, "tags") {
        Some(Value::List(l)) => {
            op.insert("tags".into(), Json::Array(l.iter().map(|t| json!(name_of(t).unwrap_or_else(|| t.display()))).collect()));
        }
        Some(t @ (Value::Text(_) | Value::Symbol(_))) => {
            op.insert("tags".into(), json!([name_of(t)]));
        }
        _ => {}
    }
    if matches!(field(doc, "deprecated"), Some(Value::Bool(true))) {
        op.insert("deprecated".into(), json!(true));
    }
    // `query: {q: "The words to search"}`.
    if let Some(Value::Record(q)) = field(doc, "query") {
        let mut params = match op.remove("parameters") {
            Some(Json::Array(p)) => p,
            _ => Vec::new(),
        };
        for (name, description) in q.iter() {
            params.retain(|p| !(p["in"] == "query" && p["name"] == **name));
            params.push(query(name, &description.display(), json!({"type": "string"})));
        }
        op.insert("parameters".into(), Json::Array(params));
    }
    if let Some(schema) = field(doc, "body").and_then(|b| model_schema(b, schemas)) {
        op.insert("requestBody".into(), json!({"required": true, "content": json_content(schema)}));
    }
    let mut responses = match op.remove("responses") {
        Some(Json::Object(r)) => r,
        _ => Map::new(),
    };
    if let Some(schema) = field(doc, "returns").and_then(|b| model_schema(b, schemas)) {
        responses.insert("200".into(), response_json("OK", schema));
    }
    // `responses: {"404": "No such thing"}`.
    if let Some(Value::Record(r)) = field(doc, "responses") {
        for (status, description) in r.iter() {
            match responses.get_mut(&**status) {
                Some(Json::Object(known)) => {
                    known.insert("description".into(), json!(description.display()));
                }
                _ => {
                    responses.insert(status.to_string(), response(&description.display()));
                }
            }
        }
    }
    op.insert("responses".into(), Json::Object(responses));
}

fn document(app: &Value, info: Map<String, Json>, extras: &[Extra]) -> Result<Json, String> {
    let mut paths: Map<String, Json> = Map::new();
    let mut schemas: Map<String, Json> = Map::new();
    let mut add = |path: String, methods: &[&str], op: Map<String, Json>| {
        let Json::Object(item) = paths.entry(path).or_insert_with(|| Json::Object(Map::new())) else { return };
        for method in methods {
            // Like the router: the first route of a method and a path answers.
            if !item.contains_key(*method) {
                item.insert(method.to_string(), Json::Object(op.clone()));
            }
        }
    };
    let routes: Vec<Value> = match field(app, "routes") {
        Some(Value::List(l)) => l.iter().cloned().collect(),
        _ => Vec::new(),
    };
    for r in &routes {
        let doc = field(r, "doc").filter(|d| matches!(d, Value::Record(_)));
        if doc.is_some_and(|d| matches!(field(d, "hidden"), Some(Value::Bool(true)))) {
            continue;
        }
        // A WebSocket route answers a handshake, not a request of the API.
        if field(r, "handler").is_some_and(|h| field(h, "socket").is_some()) {
            continue;
        }
        let method = field(r, "method").and_then(name_of).unwrap_or_else(|| "get".into()).to_ascii_lowercase();
        let pattern = Pattern::parse(&field(r, "path").map(|p| p.display()).unwrap_or_default())?;
        let resource = field(r, "handler").filter(|h| field(h, "resource").is_some());
        let methods: Vec<&str> = match method.as_str() {
            "any" if doc.is_some() => vec!["get", "post", "put", "patch", "delete"],
            "any" => continue,
            "head" | "options" if doc.is_none() => continue,
            m => vec![m],
        };
        // The rest of a path (`/files/*path`) serves files more often than an API.
        if doc.is_none() && resource.is_none() && matches!(pattern.segments.last(), Some(Segment::Rest(_))) {
            continue;
        }
        let (path, params) = openapi_path(&pattern);
        let mut op = Map::new();
        let mut id_is_integer = false;
        if let Some(h) = resource {
            let m = Model::from_value(field(h, "resource").unwrap_or(&Value::Unit))?;
            let action = field(h, "action").and_then(name_of).unwrap_or_default();
            schemas.entry(m.table.clone()).or_insert_with(|| schema(&m));
            op = resource_operation(&m, &action);
            id_is_integer = m.key == Kind::Int;
        }
        if !params.is_empty() {
            let mut all: Vec<Json> = params
                .iter()
                .map(|name| {
                    let kind = if id_is_integer && name == "id" { "integer" } else { "string" };
                    json!({"name": name, "in": "path", "required": true, "schema": {"type": kind}})
                })
                .collect();
            if let Some(Json::Array(others)) = op.remove("parameters") {
                all.extend(others);
            }
            op.insert("parameters".into(), Json::Array(all));
        }
        if let Some(d) = doc {
            describe(&mut op, d, &mut schemas);
        }
        if !op.contains_key("responses") {
            op.insert("responses".into(), json!({"200": response("OK")}));
        }
        add(path, &methods, op);
    }
    for extra in extras {
        let mut responses = Map::new();
        for (status, description) in extra.responses {
            responses.insert(status.to_string(), response(description));
        }
        let mut op = Map::new();
        op.insert("summary".into(), json!(extra.summary));
        op.insert("tags".into(), json!(["operations"]));
        op.insert("responses".into(), Json::Object(responses));
        add(extra.path.clone(), &["get"], op);
    }
    let mut document = Map::new();
    document.insert("openapi".into(), json!("3.1.0"));
    document.insert("info".into(), Json::Object(info));
    document.insert("paths".into(), Json::Object(paths));
    if !schemas.is_empty() {
        document.insert("components".into(), json!({"schemas": schemas}));
    }
    Ok(Json::Object(document))
}

/// The page of Swagger UI, and its policy: the scripts and styles of
/// jsDelivr, the one script written in the page (by its hash), nothing else.
fn swagger_page(title: &str, document_url: &str) -> (String, String) {
    let url = serde_json::to_string(document_url).unwrap_or_default().replace('<', "\\u003c");
    let script = format!("window.onload=()=>{{window.ui=SwaggerUIBundle({{url:{url},dom_id:\"#swagger-ui\"}});}};");
    let html = format!(
        "<!doctype html>\n<html lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{title}</title>\n\
<link rel=\"stylesheet\" href=\"{SWAGGER}/swagger-ui.css\">\n</head>\n<body>\n<div id=\"swagger-ui\"></div>\n\
<script src=\"{SWAGGER}/swagger-ui-bundle.js\" crossorigin></script>\n<script>{script}</script>\n</body>\n</html>\n",
        lang = escaped(&crate::runtime::default_lang()),
        title = escaped(title),
    );
    let policy = format!(
        "default-src 'self'; script-src https://cdn.jsdelivr.net {hash}; style-src https://cdn.jsdelivr.net 'unsafe-inline'; \
img-src 'self' data: https:; font-src https://cdn.jsdelivr.net data:; connect-src 'self'; object-src 'none'; \
base-uri 'self'; form-action 'self'; frame-ancestors 'none'",
        hash = crate::csp::hash_source(&script)
    );
    (html, policy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_as_openapi_writes_them() {
        let path = |p: &str| openapi_path(&Pattern::parse(p).unwrap());
        assert_eq!(path("/"), ("/".to_string(), vec![]));
        assert_eq!(path("/todos/:id/tags/:tag"), ("/todos/{id}/tags/{tag}".to_string(), vec!["id".to_string(), "tag".to_string()]));
        assert_eq!(path("/files/*path"), ("/files/{path}".to_string(), vec!["path".to_string()]));
    }

    #[test]
    fn the_swagger_page_is_allowed_by_its_policy() {
        let (html, policy) = swagger_page("<API>", "/openapi.json");
        assert!(html.contains("<title>&lt;API&gt;</title>"), "{html}");
        let inline = crate::csp::inline_scripts(&html);
        assert_eq!(inline.len(), 1);
        assert!(inline[0].contains("url:\"/openapi.json\""));
        assert!(policy.contains(&crate::csp::hash_source(inline[0])), "{policy}");
        assert!(policy.contains("script-src https://cdn.jsdelivr.net 'sha256-"));
        assert!(!policy.contains("script-src 'self'") && !policy.contains("'unsafe-inline' 'sha256"));
    }
}
