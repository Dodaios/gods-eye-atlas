//! One table describes every endpoint: how to route it, who may call it, and what OpenAPI says
//! about it. The three can therefore not disagree.

use crate::{Ctx, Problem, Server, problem};
use atlas_core::domain::BBox;
use atlas_core::{AtlasError, Caller, Permission, Result};
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, RawPathParams, RawQuery};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodFilter, on};
use axum::{Extension, Router};
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use schemars::generate::{SchemaGenerator, SchemaSettings};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::net::SocketAddr;
use std::sync::Arc;

/// For endpoints without parameters or body.
#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Nothing {}

type Handler = Arc<dyn Fn(Ctx, Input) -> BoxFuture<'static, Result<Response>> + Send + Sync>;

pub(crate) struct Input {
    pub query: Option<String>,
    pub body: Bytes,
}

pub(crate) struct Endpoint {
    method: Method,
    path: &'static str,
    /// `None`: also without signing in.
    permission: Option<Permission>,
    tag: &'static str,
    summary: &'static str,
    input: Value,
    /// Media type and, for JSON, the schema.
    output: (&'static str, Value),
    max_body: usize,
    handler: Handler,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Endpoint {
    pub fn produces(&mut self, media: &'static str) {
        self.output = (media, json!({"type": "string"}));
    }
}

impl Method {
    fn name(self) -> &'static str {
        match self {
            Method::Get => "get",
            Method::Post => "post",
            Method::Put => "put",
            Method::Patch => "patch",
            Method::Delete => "delete",
        }
    }

    fn filter(self) -> MethodFilter {
        match self {
            Method::Get => MethodFilter::GET,
            Method::Post => MethodFilter::POST,
            Method::Put => MethodFilter::PUT,
            Method::Patch => MethodFilter::PATCH,
            Method::Delete => MethodFilter::DELETE,
        }
    }

    fn has_body(self) -> bool {
        matches!(self, Method::Post | Method::Put | Method::Patch)
    }
}

const MAX_BODY: usize = 2 * 1024 * 1024;

pub(crate) struct Api {
    endpoints: Vec<Endpoint>,
    schemas: SchemaGenerator,
}

fn json_response(v: &impl Serialize) -> Result<Response> {
    let body = serde_json::to_vec(v).map_err(|e| AtlasError::Internal(e.to_string()))?;
    if body == b"null" {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    Ok(([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], body).into_response())
}

impl Api {
    pub(crate) fn new() -> Self {
        let settings = SchemaSettings::draft2020_12().with(|s| s.definitions_path = "/components/schemas".into());
        Api { endpoints: vec![], schemas: settings.into_generator() }
    }

    /// An endpoint that reads or writes the database.
    pub(crate) fn add<I, O>(
        &mut self,
        method: Method,
        path: &'static str,
        tag: &'static str,
        p: impl Into<Option<Permission>>,
        summary: &'static str,
        f: fn(&Ctx, I) -> Result<O>,
    ) where
        I: DeserializeOwned + JsonSchema + Send + 'static,
        O: Serialize + JsonSchema + Send + 'static,
    {
        let schema = self.schemas.root_schema_for::<I>().to_value();
        let handler: Handler = Arc::new(move |ctx, input| {
            let i = read::<I>(method, &schema, &input);
            async move {
                let (atlas, i) = (ctx.atlas.clone(), i?);
                json_response(&atlas.blocking(move |_| f(&ctx, i)).await?)
            }
            .boxed()
        });
        self.push::<I, O>(method, path, tag, p.into(), summary, handler);
    }

    /// An endpoint that waits for something outside, such as a provider or a model.
    pub(crate) fn waiting<I, O, F>(
        &mut self,
        method: Method,
        path: &'static str,
        tag: &'static str,
        p: impl Into<Option<Permission>>,
        summary: &'static str,
        f: fn(Ctx, I) -> F,
    ) where
        I: DeserializeOwned + JsonSchema + Send + 'static,
        O: Serialize + JsonSchema,
        F: Future<Output = Result<O>> + Send + 'static,
    {
        let schema = self.schemas.root_schema_for::<I>().to_value();
        let handler: Handler = Arc::new(move |ctx, input| {
            let i = read::<I>(method, &schema, &input);
            async move { json_response(&f(ctx, i?).await?) }.boxed()
        });
        self.push::<I, O>(method, path, tag, p.into(), summary, handler);
    }

    /// An endpoint that answers with something other than JSON.
    pub(crate) fn raw<I, F>(
        &mut self,
        method: Method,
        path: &'static str,
        tag: &'static str,
        p: impl Into<Option<Permission>>,
        summary: &'static str,
        f: fn(Ctx, I) -> F,
    ) -> &mut Endpoint
    where
        I: DeserializeOwned + JsonSchema + Send + 'static,
        F: Future<Output = Result<Response>> + Send + 'static,
    {
        let schema = self.schemas.root_schema_for::<I>().to_value();
        let handler: Handler = Arc::new(move |ctx, input| {
            let i = read::<I>(method, &schema, &input);
            async move { f(ctx, i?).await }.boxed()
        });
        self.push::<I, Nothing>(method, path, tag, p.into(), summary, handler);
        self.endpoints.last_mut().expect("just pushed")
    }

    /// An endpoint that takes a file.
    pub(crate) fn upload<O: Serialize + JsonSchema + Send + 'static>(
        &mut self,
        path: &'static str,
        tag: &'static str,
        p: Permission,
        summary: &'static str,
        max_body: usize,
        f: fn(&Ctx, &[u8]) -> Result<O>,
    ) {
        let handler: Handler = Arc::new(move |ctx, input| {
            let atlas = ctx.atlas.clone();
            async move { json_response(&atlas.blocking(move |_| f(&ctx, &input.body)).await?) }.boxed()
        });
        self.push::<Nothing, O>(Method::Post, path, tag, Some(p), summary, handler);
        let e = self.endpoints.last_mut().expect("just pushed");
        e.input = json!({"type": "string", "contentMediaType": "application/octet-stream"});
        e.max_body = max_body;
    }

    /// Describes the messages inside an event stream, which OpenAPI cannot tie to the endpoint.
    pub(crate) fn mention<T: JsonSchema>(&mut self) {
        self.schemas.subschema_for::<T>();
    }

    fn push<I: JsonSchema, O: JsonSchema>(
        &mut self,
        method: Method,
        path: &'static str,
        tag: &'static str,
        permission: Option<Permission>,
        summary: &'static str,
        handler: Handler,
    ) {
        // Query parameters are listed one by one, bodies are referenced by name.
        let input =
            if method.has_body() { self.schemas.subschema_for::<I>().to_value() } else { self.schemas.root_schema_for::<I>().to_value() };
        let output = ("application/json", self.schemas.subschema_for::<O>().to_value());
        self.endpoints.push(Endpoint { method, path, permission, tag, summary, input, output, max_body: MAX_BODY, handler });
    }

    pub(crate) fn router(&self, server: &Server) -> Router {
        let mut r = Router::new();
        for e in &self.endpoints {
            let (handler, permission, server) = (e.handler.clone(), e.permission, server.clone());
            let max_body = e.max_body;
            let serve = move |caller: Option<Extension<Caller>>,
                              path: RawPathParams,
                              peer: Option<Extension<ConnectInfo<SocketAddr>>>,
                              headers: HeaderMap,
                              RawQuery(query): RawQuery,
                              body: Body| {
                let (handler, server) = (handler.clone(), server.clone());
                async move {
                    let caller = match (caller, permission) {
                        (Some(Extension(c)), Some(p)) => match c.require(p) {
                            Ok(()) => c,
                            Err(e) => return Problem(e).into_response(),
                        },
                        (Some(Extension(c)), None) => c,
                        (None, Some(_)) => {
                            return problem(StatusCode::UNAUTHORIZED, "Sign in first", "This needs a signed-in user or an API key.");
                        }
                        // Has no rights; endpoints without a permission do not ask for any.
                        (None, None) => crate::guard::nobody(),
                    };
                    // Read only now: whoever may not do this cannot make the server hold a large body.
                    let body = match axum::body::to_bytes(body, max_body).await {
                        Ok(b) => b,
                        Err(_) => {
                            let limit = format!("At most {} kB can be sent here.", max_body / 1024);
                            return problem(StatusCode::PAYLOAD_TOO_LARGE, "Too large", &limit);
                        }
                    };
                    let path = path.iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
                    let ctx = Ctx {
                        atlas: server.0.atlas.clone(),
                        caller,
                        path,
                        session: crate::guard::cookie(&headers).map(str::to_owned),
                        address: crate::guard::address(&server.0.mode, &headers, peer.map(|p| p.0.0.ip())),
                        headers,
                        server,
                    };
                    handler(ctx, Input { query, body }).await.unwrap_or_else(|e| Problem(e).into_response())
                }
            };
            r = r.route(&format!("/api/v1{}", e.path), on(e.method.filter(), serve));
        }
        let unknown = || async { problem(StatusCode::NOT_FOUND, "Not found", "There is no such endpoint. See /api/v1/openapi.json.") };
        r.route("/api/{*rest}", axum::routing::any(unknown))
    }

    /// The OpenAPI 3.1 description.
    pub(crate) fn openapi(&self) -> Value {
        let mut schemas = self.schemas.clone();
        let mut paths = Map::new();
        for e in &self.endpoints {
            let path_params = e.path.split('/').filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'));
            let mut parameters: Vec<Value> =
                path_params.map(|p| json!({"name": p, "in": "path", "required": true, "schema": {"type": "string"}})).collect();
            let mut op = json!({
                "tags": [e.tag],
                "summary": e.summary,
                "operationId": operation_id(e),
                "responses": {
                    "200": {"description": "Success", "content": {e.output.0: {"schema": e.output.1}}},
                    "default": {"description": "Error", "content": {"application/problem+json": {"schema": {"$ref": "#/components/schemas/Problem"}}}},
                },
                "security": if e.permission.is_some() { json!([{"key": []}, {"session": []}]) } else { json!([]) },
            });
            if e.output.1 == json!({"type": "null"}) {
                op["responses"].as_object_mut().map(|r| r.remove("200"));
                op["responses"]["204"] = json!({"description": "Done"});
            }
            if let Some(p) = e.permission {
                op["x-permission"] = json!(format!("{p:?}"));
            }
            if e.method.has_body() {
                let media = if e.input["contentMediaType"].is_string() { "application/octet-stream" } else { "application/json" };
                if !e.input["$ref"].as_str().is_some_and(|r| r.ends_with("/Nothing")) {
                    op["requestBody"] = json!({"required": true, "content": {media: {"schema": e.input}}});
                }
            } else if let Some(properties) = e.input["properties"].as_object() {
                let required = e.input["required"].as_array().cloned().unwrap_or_default();
                for (name, schema) in properties {
                    let mut p = json!({"name": name, "in": "query", "required": required.contains(&json!(name)), "schema": query_schema(name, schema)});
                    if let Some(d) = schema["description"].as_str() {
                        p["description"] = json!(d);
                    }
                    if kinds(schema).contains(&"array") {
                        p["style"] = json!("form");
                        p["explode"] = json!(false);
                    }
                    parameters.push(p);
                }
            }
            if !parameters.is_empty() {
                op["parameters"] = json!(parameters);
            }
            let item = paths.entry(format!("/api/v1{}", e.path)).or_insert_with(|| json!({}));
            item[e.method.name()] = op;
        }
        let mut components = schemas.take_definitions(true);
        components.remove("Nothing");
        components.insert(
            "Problem".into(),
            json!({"type": "object", "description": "RFC 9457", "required": ["title", "status", "detail"], "properties": {"type": {"type": "string"}, "title": {"type": "string"}, "status": {"type": "integer"}, "detail": {"type": "string"}}}),
        );
        json!({
            "openapi": "3.1.0",
            "info": {
                "title": "God's Eye Atlas",
                "version": env!("CARGO_PKG_VERSION"),
                "description": "Interface of one installation. Each answer obeys the policy of the source it comes from: a key sees the sources it was granted and the fields the policy approves. Times are UTC (RFC 3339), positions are WGS 84 with longitude first.",
                "license": {"name": "MIT", "identifier": "MIT"},
            },
            "servers": [{"url": "/"}],
            "paths": paths,
            "components": {
                "schemas": components,
                "securitySchemes": {
                    "key": {"type": "http", "scheme": "bearer", "description": "An API key, created under Settings."},
                    "session": {"type": "apiKey", "in": "cookie", "name": crate::guard::COOKIE},
                },
            },
        })
    }
}

/// `GET /boards/{id}/export` becomes `getBoardsExport`.
fn operation_id(e: &Endpoint) -> String {
    let mut id = e.method.name().to_owned();
    let last_is_parameter = e.path.ends_with('}');
    for part in e.path.split(['/', '-', '.']).filter(|p| !p.is_empty() && !p.starts_with('{')) {
        let mut c = part.chars();
        id.extend(c.next().map(|f| f.to_ascii_uppercase()));
        id.push_str(c.as_str());
    }
    if last_is_parameter { id + "ById" } else { id }
}

/// The JSON types a property may have.
fn kinds(schema: &Value) -> Vec<&str> {
    let mut out: Vec<&str> = match &schema["type"] {
        Value::String(s) => vec![s],
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    out.extend(schema["anyOf"].as_array().into_iter().flatten().flat_map(kinds));
    out
}

fn query_schema(name: &str, schema: &Value) -> Value {
    if name == "bbox" {
        return json!({"type": "string", "description": "`west,south,east,north` in degrees", "examples": ["5.8,47.2,15.1,55.1"]});
    }
    schema.clone()
}

/// Reads the query of a GET or the body of everything else into `I`.
fn read<I: DeserializeOwned>(method: Method, schema: &Value, input: &Input) -> Result<I> {
    let invalid = |e: serde_json::Error| AtlasError::Invalid(e.to_string());
    if method.has_body() {
        return serde_json::from_slice(if input.body.is_empty() { b"{}" } else { &input.body }).map_err(invalid);
    }
    serde_json::from_value(query_value(schema, input.query.as_deref().unwrap_or_default())?).map_err(invalid)
}

fn query_value(schema: &Value, query: &str) -> Result<Value> {
    let mut out = Map::new();
    let pairs = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(
        &format!("/?{query}").parse().map_err(|_| AtlasError::Invalid("the query is not valid".into()))?,
    );
    let pairs = pairs.map_err(|e| AtlasError::Invalid(e.body_text()))?.0;
    for (name, text) in pairs {
        // A misspelled filter that is silently ignored would return the wrong data.
        let p = schema["properties"].get(&name).ok_or_else(|| AtlasError::Invalid(format!("unknown parameter {name}")))?;
        if text.is_empty() {
            continue;
        }
        let types = kinds(p);
        let bad = |what: &str| AtlasError::Invalid(format!("{name} must be {what}"));
        let value = if name == "bbox" {
            serde_json::to_value(BBox::parse(&text).map_err(|e| AtlasError::Invalid(e.to_string()))?).unwrap_or_default()
        } else if types.contains(&"array") {
            text.split(',').map(|s| json!(s)).collect()
        } else if types.contains(&"integer") {
            json!(text.parse::<i64>().map_err(|_| bad("a whole number"))?)
        } else if types.contains(&"number") {
            json!(text.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| bad("a number"))?)
        } else if types.contains(&"boolean") {
            json!(text.parse::<bool>().map_err(|_| bad("true or false"))?)
        } else {
            json!(text)
        };
        match (out.get_mut(&name), value) {
            (Some(Value::Array(a)), Value::Array(more)) => a.extend(more),
            (Some(_), _) => return Err(AtlasError::Invalid(format!("{name} is given twice"))),
            (None, v) => drop(out.insert(name, v)),
        }
    }
    Ok(Value::Object(out))
}
