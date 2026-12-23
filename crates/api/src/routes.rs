use crate::endpoint::Method::*;
use crate::endpoint::{Api, Nothing};
use crate::{Ctx, Mode, guard, live};
use atlas_core::domain::*;
use atlas_core::storage::PointQuery;
use atlas_core::*;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

const MAX_IMPORT: usize = 64 * 1024 * 1024;
const MAX_PREFERENCES: usize = 256 * 1024;

#[rustfmt::skip]
pub(crate) fn api() -> Api {
    use Permission::*;
    let mut a = Api::new();

    a.add(Get, "/health", "installation", None, "Whether the server answers", health);
    a.add(Get, "/meta", "installation", None, "Version, mode and rights of the caller", meta);
    a.raw(Get, "/openapi.json", "installation", None, "This description", openapi).produces("application/json");
    a.raw(Post, "/session", "installation", None, "Sign in", sign_in).produces("application/json");
    a.raw(Delete, "/session", "installation", None, "Sign out", sign_out).produces("application/json");
    a.add(Get, "/preferences", "installation", Read, "Saved views and display settings of the caller", preferences);
    a.add(Put, "/preferences", "installation", Read, "Replace saved views and display settings", set_preferences);

    a.add(Get, "/sources", "sources", Read, "Data sources with licence, coverage and state", |c, _: Nothing| c.atlas.sources(&c.viewer()));
    a.waiting(Post, "/sources/{id}/refresh", "sources", Administer, "Ask the provider for new data now", refresh);
    a.add(Patch, "/sources/{id}", "sources", Administer, "Switch a source on or off", |c, s: Switch| c.atlas.set_source_enabled(c.id(), s.enabled, &c.actor()));
    a.add(Put, "/sources/{id}/credential", "sources", Administer, "Store or remove the credential a source needs", |c, s: Secret| c.atlas.set_credential(c.id(), s.value.as_deref(), &c.actor()));

    a.add(Get, "/layers", "map", Read, "Layers of the map", |c, _: Nothing| c.atlas.layers(&c.viewer()));
    a.add(Get, "/layers/{id}", "map", Read, "Features of a layer as GeoJSON, or totals per cell if there are too many", |c, q: LayerQuery| c.atlas.layer_data(&c.viewer(), c.id(), &q));
    a.waiting(Post, "/layers/{id}/look", "map", Read, "Ask the provider about the part of the Earth being looked at, if the layer needs that", look);
    a.raw(Get, "/tiles/streets/{z}/{x}/{y}", "map", Read, "A piece of the street map (Mapbox vector tile)", street_tile).produces("application/x-protobuf");
    a.raw(Get, "/tiles/satellite/{z}/{x}/{y}", "map", Read, "A piece of the latest daily satellite picture", satellite_tile).produces("image/jpeg");
    a.add(Get, "/grids", "map", Read, "Stored weather grids without their values", |c, _: Nothing| c.atlas.grids(&c.viewer()));
    a.add(Get, "/grids/{id}", "map", Read, "The grid of a metric closest to a time", |c, q: At| c.atlas.grid(&c.viewer(), c.id(), q.at));
    a.add(Get, "/weather", "map", Read, "Model weather at a position", |c, q: Position| c.atlas.weather_at(&c.viewer(), q.checked()?, q.at));
    a.add(Get, "/places", "map", Read, "Cities and airports by name", |_, q: PlaceQuery| Ok(places::find(&q.q, q.limit.unwrap_or(8).min(50))));

    a.add(Get, "/records", "records", Read, "Records by kind, area, time, value and text", |c, f: RecordFilter| c.atlas.records(&c.viewer(), &f));
    a.add(Get, "/records/{id}", "records", Read, "One record", |c, _: Nothing| {
        c.atlas.moving_record(&c.viewer(), c.id()).unwrap_or_else(|| c.atlas.record(&c.viewer(), c.id()))
    });
    a.add(Get, "/records/{id}/revisions", "records", Read, "All stored revisions of a record", |c, _: Nothing| c.atlas.revisions(&c.viewer(), c.id()));
    a.raw(Get, "/records/{id}/preview", "records", Read, "The preview of a satellite scene, or what a camera shows now", preview).produces("image/*");
    a.add(Get, "/comparisons", "records", Read, "Difference between the same field of two records", |c, q: Pair| c.atlas.compare_records(&c.viewer(), &q.left, &q.right, &q.field));
    a.add(Get, "/records/{id}/weather", "records", Read, "Weather beside the totals of an airport", |c, _: Nothing| c.atlas.weather_beside(&c.viewer(), c.id()));
    a.raw(Get, "/exports/records", "records", Export, "Records as CSV, GeoJSON or JSON", export_records).produces("text/csv");
    a.waiting(Get, "/water-changes", "records", Read, "Water surface in two satellite scenes of the same tile", water_change);

    a.add(Get, "/series", "series", Read, "Time series", |c, _: Nothing| c.atlas.list_series(&c.viewer()));
    a.add(Get, "/series/{id}", "series", Read, "Values of a time series", |c, q: Range| c.atlas.series(&c.viewer(), c.id(), &PointQuery { from: q.from, to: q.to, as_of: q.as_of, latest_issue: !q.all_issues }));
    a.add(Get, "/series/{id}/forecast", "series", Read, "Official and local statistical forecast with its measured accuracy", |c, q: Horizon| c.atlas.forecast(&c.viewer(), c.id(), q.hours.unwrap_or(48), q.as_of));

    a.add(Get, "/activity", "activity", Read, "The journal, newest first", |c, f: ActivityFilter| c.atlas.activity(&c.viewer(), &f));
    a.raw(Get, "/activity/stream", "activity", Read, "The journal as server-sent events", live::activity).produces("text/event-stream");

    a.add(Get, "/boards", "boards", BoardsRead, "Research boards", |c, _: Nothing| c.atlas.boards());
    a.add(Post, "/boards", "boards", BoardsWrite, "Create a board", |c, b: BoardText| c.atlas.create_board(&b.title, &b.description, &c.actor()));
    a.add(Get, "/boards/{id}", "boards", BoardsRead, "Cards and connections", |c, _: Nothing| c.atlas.board(&c.viewer(), c.id()));
    a.add(Put, "/boards/{id}", "boards", BoardsWrite, "Rename a board", |c, b: BoardText| c.atlas.update_board(c.id(), &b.title, &b.description));
    a.add(Delete, "/boards/{id}", "boards", BoardsWrite, "Delete a board", |c, _: Nothing| c.atlas.delete_board(c.id(), &c.actor()));
    a.add(Post, "/boards/{id}/changes", "boards", BoardsWrite, "Apply a set of changes together", |c, p: BoardPatch| { c.atlas.change_board(&c.viewer(), c.id(), p, &c.actor())?; c.atlas.board(&c.viewer(), c.id()) });
    a.add(Post, "/boards/{id}/records", "boards", BoardsWrite, "Pin a record", pin);
    a.add(Post, "/boards/{id}/comparisons", "boards", BoardsWrite, "Add a calculation from two pinned records", |c, p: Pair| c.atlas.compare_cards(&c.viewer(), c.id(), &p.left, &p.right, &p.field, &c.actor()));
    a.add(Post, "/boards/{id}/weather-hypotheses", "boards", BoardsWrite, "Note that weather could play a part in the delays of an airport", |c, p: Pin| c.atlas.note_weather_hypothesis(&c.viewer(), c.id(), &p.record_id, [p.x, p.y], &c.actor()));
    a.add(Post, "/boards/{id}/answers", "boards", BoardsWrite, "Pin an answer of a model", |c, p: PinAnswer| c.atlas.pin_answer(&c.viewer(), c.id(), &p.answer_id, [p.x, p.y], &c.actor()));
    a.raw(Get, "/boards/{id}/export", "boards", Export, "A board as JSON, Markdown or GeoJSON", export_board).produces("application/json");

    a.add(Get, "/missions", "missions", MissionsRead, "Research missions", |c, _: Nothing| c.atlas.missions(&c.viewer()));
    a.add(Post, "/missions", "missions", MissionsWrite, "Start a mission", |c, d: MissionDraft| c.atlas.create_mission(d, &c.caller));
    a.add(Get, "/missions/{id}", "missions", MissionsRead, "State, steps and findings", |c, _: Nothing| c.atlas.mission(&c.viewer(), c.id()));
    a.add(Post, "/missions/{id}/pause", "missions", MissionsWrite, "Pause", |c, _: Nothing| c.atlas.pause_mission(&c.viewer(), c.id(), &c.actor()));
    a.add(Post, "/missions/{id}/resume", "missions", MissionsWrite, "Resume", |c, _: Nothing| c.atlas.resume_mission(&c.viewer(), c.id(), &c.actor()));
    a.add(Post, "/missions/{id}/cancel", "missions", MissionsWrite, "Cancel for good", |c, _: Nothing| c.atlas.cancel_mission(&c.viewer(), c.id(), &c.actor()));

    a.add(Get, "/load", "missions", MissionsRead, "How busy the computer is, and whether missions wait", |c, _: Nothing| c.atlas.load());
    a.add(Put, "/settings/map", "installation", Administer, "Whether detailed maps are fetched", |c, s: MapSettings| c.atlas.set_map_settings(s, &c.actor()));
    a.add(Put, "/settings/load", "installation", Administer, "Limits for background work", |c, l: LoadLimits| c.atlas.set_load_limits(l, &c.actor()));

    a.waiting(Get, "/ai", "ai", UseAi, "Model providers and whether they can be used", ai);
    a.add(Put, "/ai", "ai", Administer, "Change providers, default model and what is allowed", |c, s: AiSettings| c.atlas.set_ai_settings(s, &c.actor()));
    a.add(Put, "/ai/providers/{id}/credential", "ai", Administer, "Store or remove a provider's credential", |c, s: Secret| c.atlas.set_ai_credential(c.id(), s.value.as_deref(), &c.actor()));
    a.raw(Post, "/ai/answers", "ai", UseAi, "Ask a model that may use the read-only tools", live::ask).produces("text/event-stream");
    // The stream consists of `progress` messages and ends with one `answer` or one `problem`.
    a.mention::<atlas_core::models::Event>();
    a.mention::<atlas_core::Answer>();
    a.add(Get, "/tools", "ai", CallTools, "The read-only tools", |c, _: Nothing| Ok(c.atlas.tools()));
    a.add(Post, "/tools/{id}", "ai", CallTools, "Run a tool", |c, args: Map<String, Value>| c.atlas.call_tool_as(&c.actor(), &c.viewer(), c.id(), Value::Object(args)));

    a.add(Get, "/integrations", "integrations", Administer, "Sources connected by manifest", |c, _: Nothing| c.atlas.integrations());
    a.add(Put, "/integrations", "integrations", Administer, "Save a manifest as a draft; it has no effect before it is approved", |c, m: Manifest| c.atlas.save_integration(m.manifest, &c.actor()));
    a.waiting(Post, "/integrations/preview", "integrations", Administer, "What a manifest would produce, without storing anything", preview_integration);
    a.add(Post, "/integrations/{id}/approve", "integrations", Administer, "Approve exactly the reviewed manifest", |c, d: Digest| c.atlas.approve_integration(c.id(), &d.digest, &c.actor()));
    a.add(Post, "/integrations/{id}/disable", "integrations", Administer, "Disable at once", |c, _: Nothing| c.atlas.disable_integration(c.id(), &c.actor()));
    a.add(Delete, "/integrations/{id}", "integrations", Administer, "Remove the integration and its records", |c, _: Nothing| c.atlas.delete_integration(c.id(), &c.actor()).map(|deleted| Deleted { deleted }));
    a.upload("/integrations/{id}/file", "integrations", Administer, "Import a file through an approved manifest", MAX_IMPORT, |c, body| c.atlas.import_file(c.id(), body, &c.actor()));

    a.waiting(Post, "/catalog/search", "integrations", Administer, "Look for datasets in an open-data catalogue", search_catalog);
    a.waiting(Post, "/catalog/file", "integrations", Administer, "The contents of a file of a catalogue, without storing it", catalog_file);

    a.add(Get, "/keys", "access", Administer, "API keys without their secrets", |c, _: Nothing| c.atlas.api_keys());
    a.add(Post, "/keys", "access", Administer, "Create a key; its secret is shown once", |c, k: NewApiKey| c.atlas.create_api_key(k, &c.actor()));
    a.add(Post, "/keys/{id}/rotate", "access", Administer, "Replace a key; the old one ends at once", |c, _: Nothing| c.atlas.rotate_api_key(c.id(), &c.actor()));
    a.add(Delete, "/keys/{id}", "access", Administer, "Revoke a key", |c, _: Nothing| c.atlas.revoke_api_key(c.id(), &c.actor()));
    a.add(Get, "/keys/{id}/requests", "access", Administer, "Latest requests made with a key", |c, _: Nothing| Ok(c.atlas.db().api_access(c.id(), 200)?));
    a.add(Get, "/users", "access", Administer, "People who can sign in", |c, _: Nothing| c.atlas.users());
    a.add(Post, "/users", "access", Administer, "Add a person", |c, u: NewUser| c.atlas.create_user(u, &c.actor()));
    a.add(Put, "/users/{id}/password", "access", Administer, "Set a password by user name; ends all sessions of that person", |c, p: Password| c.atlas.set_password(c.id(), &p.password, &c.actor()));
    a.add(Delete, "/users/{id}", "access", Administer, "Remove a person", |c, _: Nothing| c.atlas.delete_user(c.id(), &c.actor()));

    a.add(Get, "/settings", "installation", Administer, "Network use, reference search and storage", settings);
    a.add(Put, "/settings/network", "installation", Administer, "Switch all network use off or on", |c, s: Offline| c.atlas.set_offline(s.offline, &c.actor()));
    a.add(Put, "/settings/research", "installation", Administer, "Reference search for missions", |c, s: ResearchSettings| c.atlas.set_research_settings(s, &c.actor()));
    a.add(Post, "/backups", "installation", Administer, "Write a consistent copy of the database", |c, _: Nothing| Ok(Backup { path: c.atlas.backup(None, &c.actor())?.display().to_string() }));
    a
}

#[derive(Serialize, JsonSchema)]
struct Health {
    status: &'static str,
}

fn health(_: &Ctx, _: Nothing) -> Result<Health> {
    Ok(Health { status: "ok" })
}

#[derive(Serialize, JsonSchema)]
struct Meta {
    version: &'static str,
    /// `local` or `self_hosted`
    mode: &'static str,
    /// `null` if nobody is signed in.
    caller: Option<Who>,
    offline: bool,
    /// Started without network use; it cannot be switched on from here.
    offline_forced: bool,
    /// Streets and satellite pictures can be asked for at `/tiles/…`.
    detailed_map: bool,
    now: Timestamp,
}

#[derive(Serialize, JsonSchema)]
struct Who {
    name: String,
    permissions: Vec<String>,
}

fn meta(c: &Ctx, _: Nothing) -> Result<Meta> {
    use Permission::*;
    let all = [Read, BoardsRead, BoardsWrite, MissionsRead, MissionsWrite, CallTools, UseAi, Export, Administer];
    let permissions: Vec<String> = all.into_iter().filter(|p| c.caller.may(*p)).map(|p| format!("{p:?}")).collect();
    Ok(Meta {
        version: env!("CARGO_PKG_VERSION"),
        mode: if matches!(c.server.0.mode, Mode::Local { .. }) { "local" } else { "self_hosted" },
        caller: (!permissions.is_empty()).then(|| Who { name: c.actor(), permissions }),
        offline: c.atlas.network().is_offline(),
        offline_forced: c.atlas.offline_is_forced(),
        detailed_map: c.atlas.map_settings()?.details,
        now: c.atlas.now(),
    })
}

async fn openapi(c: Ctx, _: Nothing) -> Result<Response> {
    Ok(([(header::CONTENT_TYPE, "application/json")], c.server.0.openapi.clone()).into_response())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SignIn {
    name: String,
    password: String,
}

async fn sign_in(c: Ctx, s: SignIn) -> Result<Response> {
    let Mode::SelfHosted { public_url } = &c.server.0.mode else {
        return Err(AtlasError::Invalid("local installations have no accounts".into()));
    };
    // Longer ones cannot exist; refused before anything is remembered or calculated.
    if s.name.chars().count() > 60 || s.password.len() > 1000 {
        return Err(AtlasError::Forbidden("name or password is wrong".into()));
    }
    guard::allow_sign_in(&c.server, &s.name, &c.address)?;
    let _turn = c.server.0.sign_ins.acquire().await.map_err(|e| AtlasError::Internal(e.to_string()))?;
    let name = s.name.clone();
    let issued = c.atlas.blocking(move |a| a.sign_in(&s.name, &s.password)).await?;
    c.server.0.limits.remember(&name, &c.address);
    let cookie = guard::session_cookie(&issued.secret, Some(14), public_url.starts_with("https://"));
    Ok(([(header::SET_COOKIE, cookie), (header::CONTENT_TYPE, "application/json".into())], json!(issued.item).to_string()).into_response())
}

async fn sign_out(c: Ctx, _: Nothing) -> Result<Response> {
    let secure = matches!(&c.server.0.mode, Mode::SelfHosted { public_url } if public_url.starts_with("https://"));
    if let Some(secret) = c.session {
        c.atlas.blocking(move |a| a.sign_out(&secret)).await?;
    }
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, guard::session_cookie("", Some(0), secure))]).into_response())
}

/// Whatever the interface wants to remember; the server only stores it.
#[derive(Serialize, Deserialize, JsonSchema, Default)]
#[serde(transparent)]
struct Preferences(Map<String, Value>);

/// Two keys may have the same name, so what belongs to whom goes by id.
fn preferences_of(c: &Ctx) -> String {
    match c.caller.owner() {
        Owner::Operator => "preferences/operator".into(),
        Owner::User(id) | Owner::Key(id) => format!("preferences/{id}"),
    }
}

fn preferences(c: &Ctx, _: Nothing) -> Result<Preferences> {
    Ok(c.atlas.db().setting(&preferences_of(c))?.unwrap_or_default())
}

fn set_preferences(c: &Ctx, p: Preferences) -> Result<Preferences> {
    if serde_json::to_string(&p.0).map_or(usize::MAX, |s| s.len()) > MAX_PREFERENCES {
        return Err(AtlasError::Invalid("the settings are too large".into()));
    }
    c.atlas.db().set_setting(&preferences_of(c), &p)?;
    Ok(p)
}

async fn refresh(c: Ctx, _: Nothing) -> Result<RefreshReport> {
    c.atlas.refresh(c.id()).await
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Switch {
    enabled: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Secret {
    /// `null` removes it.
    value: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct At {
    at: Option<Timestamp>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Position {
    lon: f64,
    lat: f64,
    at: Option<Timestamp>,
}

impl Position {
    fn checked(&self) -> Result<[f64; 2]> {
        if !(-180.0..=180.0).contains(&self.lon) || !(-90.0..=90.0).contains(&self.lat) {
            return Err(AtlasError::Invalid("the position is outside the Earth's surface".into()));
        }
        Ok([self.lon, self.lat])
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PlaceQuery {
    q: String,
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Pair {
    left: String,
    right: String,
    /// `value` or an attribute such as `depth_km`.
    field: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Range {
    from: Option<Timestamp>,
    to: Option<Timestamp>,
    /// Values as they were known at this time.
    as_of: Option<Timestamp>,
    /// Every published forecast instead of the newest one.
    #[serde(default)]
    all_issues: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Horizon {
    hours: Option<u32>,
    /// Calculates the forecast from what was known then.
    as_of: Option<Timestamp>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Look {
    bbox: BBox,
}

async fn look(c: Ctx, q: Look) -> Result<LookReport> {
    c.atlas.look_at(&c.viewer(), c.id(), q.bbox).await
}

async fn street_tile(c: Ctx, _: Nothing) -> Result<Response> {
    tile(c, Background::Streets).await
}

async fn satellite_tile(c: Ctx, _: Nothing) -> Result<Response> {
    tile(c, Background::Satellite).await
}

async fn tile(c: Ctx, map: Background) -> Result<Response> {
    let n = |k: &str| {
        c.path
            .iter()
            .find(|(name, _)| name == k)
            .and_then(|(_, v)| v.parse::<u32>().ok())
            .ok_or_else(|| AtlasError::Invalid(format!("{k} is not a number")))
    };
    let z = u8::try_from(n("z")?).map_err(|_| AtlasError::Invalid("z is too large".into()))?;
    let found = match c.atlas.tile(map, z, n("x")?, n("y")?).await {
        // Without the internet a missing piece is no fault; the outlines of the program stay below.
        Err(AtlasError::Unavailable(_)) if c.atlas.network().is_offline() => None,
        other => other?,
    };
    Ok(match found {
        Some(b) => ([(header::CONTENT_TYPE, map.media_type()), (header::CACHE_CONTROL, "private, max-age=86400")], b).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
struct WhichView {
    /// For cameras that look in several directions, counted from 0.
    view: usize,
    /// Any number. Another one makes a page ask for a new picture.
    #[serde(rename = "t")]
    _again: Option<u64>,
}

async fn preview(c: Ctx, q: WhichView) -> Result<Response> {
    let p = c.atlas.preview_image(&c.viewer(), c.id(), q.view).await?;
    let keep = if p.keep { "private, max-age=604800" } else { "no-store" };
    Ok(([(header::CONTENT_TYPE, p.media_type), (header::CACHE_CONTROL, keep)], p.body).into_response())
}

fn attachment(name: &str, media: &'static str, body: String) -> Response {
    (
        [
            (header::CONTENT_TYPE, media.to_owned()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
            (header::CACHE_CONTROL, "no-store".into()),
        ],
        body,
    )
        .into_response()
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportQuery {
    #[serde(default)]
    format: RecordFormat,
    #[serde(flatten)]
    filter: RecordFilter,
}

async fn export_records(c: Ctx, q: ExportQuery) -> Result<Response> {
    let (name, media) = match q.format {
        RecordFormat::Csv => ("records.csv", "text/csv; charset=utf-8"),
        RecordFormat::Geojson => ("records.geojson", "application/geo+json"),
        RecordFormat::Json => ("records.json", "application/json"),
    };
    let (viewer, actor) = (c.viewer(), c.actor());
    let body = c.atlas.blocking(move |a| a.export_records(&viewer, &q.filter, q.format, &actor)).await?;
    Ok(attachment(name, media, body))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BoardFormat {
    format: ExportFormat,
}

async fn export_board(c: Ctx, q: BoardFormat) -> Result<Response> {
    let (name, media) = match q.format {
        ExportFormat::Json => ("board.json", "application/json"),
        ExportFormat::Markdown => ("board.md", "text/markdown; charset=utf-8"),
        ExportFormat::Geojson => ("board.geojson", "application/geo+json"),
    };
    c.caller.require(Permission::BoardsRead)?;
    let (id, viewer) = (c.id().to_owned(), c.viewer());
    let body = c.atlas.blocking(move |a| a.export_board(&viewer, &id, q.format)).await?;
    Ok(attachment(name, media, body))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WaterQuery {
    earlier: String,
    later: String,
    bbox: Option<BBox>,
}

#[derive(Serialize, JsonSchema)]
struct WaterView {
    #[serde(flatten)]
    change: WaterChange,
    /// One byte per pixel, base64, row by row from the north-west: 0 unknown, 1 land, 2 water in
    /// both, 3 gained, 4 lost.
    classes: String,
}

async fn water_change(c: Ctx, q: WaterQuery) -> Result<WaterView> {
    let change = c.atlas.water_change(&c.viewer(), &q.earlier, &q.later, q.bbox).await?;
    let classes = base64::engine::general_purpose::STANDARD.encode(&change.raster.classes);
    Ok(WaterView { change, classes })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BoardText {
    title: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Pin {
    record_id: String,
    x: f64,
    y: f64,
}

fn pin(c: &Ctx, p: Pin) -> Result<BoardNode> {
    c.atlas.pin_record(&c.viewer(), c.id(), &p.record_id, [p.x, p.y], &c.actor())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PinAnswer {
    answer_id: String,
    x: f64,
    y: f64,
}

#[derive(Serialize, JsonSchema)]
struct AiView {
    default_model: Option<String>,
    allow_external: bool,
    allow_billable: bool,
    providers: Vec<ProviderStatus>,
}

async fn ai(c: Ctx, _: Nothing) -> Result<AiView> {
    let s = c.atlas.ai_settings()?;
    Ok(AiView {
        default_model: s.default_model,
        allow_external: s.allow_external,
        allow_billable: s.allow_billable,
        providers: c.atlas.ai_status().await?,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Manifest {
    manifest: Value,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PreviewRequest {
    manifest: Value,
    /// A document to try the mapping on. Without it, the address in the manifest is asked.
    sample: Option<String>,
}

async fn preview_integration(c: Ctx, p: PreviewRequest) -> Result<IntegrationPreview> {
    c.atlas.preview_integration(p.manifest, p.sample.map(String::into_bytes)).await
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CatalogSearch {
    /// Address of a catalogue that runs CKAN, without `/api`.
    address: String,
    words: String,
}

async fn search_catalog(c: Ctx, q: CatalogSearch) -> Result<CatalogPage> {
    c.atlas.search_catalog(&q.address, &q.words, &c.actor()).await
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CatalogAddress {
    /// The catalogue that names the file.
    catalog: String,
    url: String,
}

#[derive(Serialize, JsonSchema)]
struct Contents {
    text: String,
}

async fn catalog_file(c: Ctx, q: CatalogAddress) -> Result<Contents> {
    Ok(Contents { text: c.atlas.read_catalog_file(&q.catalog, &q.url, &c.actor()).await? })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Digest {
    digest: String,
}

#[derive(Serialize, JsonSchema)]
struct Deleted {
    deleted: usize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Password {
    password: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Offline {
    offline: bool,
}

#[derive(Serialize, JsonSchema)]
struct Settings {
    offline: bool,
    offline_forced: bool,
    research: ResearchSettings,
    map: MapSettings,
    storage: Map<String, Value>,
    data_dir: String,
}

fn settings(c: &Ctx, _: Nothing) -> Result<Settings> {
    Ok(Settings {
        offline: c.atlas.network().is_offline(),
        offline_forced: c.atlas.offline_is_forced(),
        research: c.atlas.research_settings()?,
        map: c.atlas.map_settings()?,
        storage: c.atlas.storage_summary()?,
        data_dir: c.atlas.data_dir().display().to_string(),
    })
}

#[derive(Serialize, JsonSchema)]
struct Backup {
    path: String,
}
