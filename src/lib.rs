use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    extract::{Path as RoutePath, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAX_TTL_SECONDS: u64 = 86_400;

#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);

impl Store {
    pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS resources (id TEXT PRIMARY KEY NOT NULL);
             CREATE TABLE IF NOT EXISTS leases (
                 resource_id TEXT PRIMARY KEY NOT NULL REFERENCES resources(id),
                 lease_id TEXT NOT NULL,
                 holder TEXT NOT NULL,
                 purpose TEXT,
                 expires_at_ms INTEGER NOT NULL
             );",
        )?;
        Ok(Self(Arc::new(Mutex::new(db))))
    }
}

pub fn app(store: Store) -> Router {
    Router::new()
        .route("/", get(|| async { Redirect::temporary("/docs") }))
        .route("/docs", get(docs))
        .route("/docs/", get(docs))
        .route("/docs/guide.md", get(docs))
        .route("/resources", post(create_resource).get(list_resources))
        .route("/resources/{resource_id}", get(get_resource))
        .route("/resources/{resource_id}/leases", post(acquire))
        .route(
            "/resources/{resource_id}/leases/{lease_id}",
            axum::routing::delete(release),
        )
        .route(
            "/resources/{resource_id}/leases/{lease_id}/renew",
            post(renew),
        )
        .with_state(store)
}

async fn docs() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/markdown; charset=utf-8")],
        include_str!("../docs/api.md"),
    )
}

#[derive(Serialize)]
struct ApiError {
    error: &'static str,
}

type ApiResult<T> = Result<T, Error>;
struct Error(StatusCode, &'static str);
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(ApiError { error: self.1 })).into_response()
    }
}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("database error: {error}");
        Self(StatusCode::SERVICE_UNAVAILABLE, "storage_unavailable")
    }
}
fn internal() -> Error {
    Error(StatusCode::SERVICE_UNAVAILABLE, "storage_unavailable")
}
fn now_ms() -> ApiResult<i64> {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "clock_unavailable"))?
        .as_millis();
    i64::try_from(ms).map_err(|_| Error(StatusCode::SERVICE_UNAVAILABLE, "clock_unavailable"))
}
fn expiration(now: i64, seconds: u64) -> ApiResult<i64> {
    if !(1..=MAX_TTL_SECONDS).contains(&seconds) {
        return Err(Error(StatusCode::BAD_REQUEST, "invalid_ttl_seconds"));
    }
    now.checked_add((seconds * 1000) as i64)
        .ok_or(Error(StatusCode::BAD_REQUEST, "invalid_ttl_seconds"))
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn valid_label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateResource {
    id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AcquireRequest {
    holder: String,
    purpose: Option<String>,
    ttl_seconds: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RenewRequest {
    ttl_seconds: u64,
}
#[derive(Serialize)]
struct LeaseView {
    holder: String,
    purpose: Option<String>,
    expires_at_ms: i64,
}
#[derive(Serialize)]
struct ResourceView {
    id: String,
    lease: Option<LeaseView>,
}
#[derive(Serialize)]
struct LeaseGranted {
    lease_id: String,
    expires_at_ms: i64,
}

async fn create_resource(
    State(store): State<Store>,
    Json(req): Json<CreateResource>,
) -> ApiResult<impl IntoResponse> {
    if !valid_id(&req.id) {
        return Err(Error(StatusCode::BAD_REQUEST, "invalid_resource_id"));
    }
    let db = store.0.lock().map_err(|_| internal())?;
    let added = db.execute("INSERT OR IGNORE INTO resources(id) VALUES (?1)", [&req.id])?;
    if added == 0 {
        return Err(Error(StatusCode::CONFLICT, "resource_exists"));
    }
    Ok((
        StatusCode::CREATED,
        Json(ResourceView {
            id: req.id,
            lease: None,
        }),
    ))
}

fn resource_view(db: &Connection, id: &str, now: i64) -> rusqlite::Result<Option<ResourceView>> {
    db.query_row(
        "SELECT r.id, l.holder, l.purpose, l.expires_at_ms FROM resources r
         LEFT JOIN leases l ON l.resource_id = r.id AND l.expires_at_ms > ?2 WHERE r.id = ?1",
        params![id, now],
        |row| {
            let holder: Option<String> = row.get(1)?;
            Ok(ResourceView {
                id: row.get(0)?,
                lease: match holder {
                    Some(holder) => Some(LeaseView {
                        holder,
                        purpose: row.get(2)?,
                        expires_at_ms: row.get(3)?,
                    }),
                    None => None,
                },
            })
        },
    )
    .optional()
}
async fn get_resource(
    State(store): State<Store>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Json<ResourceView>> {
    let db = store.0.lock().map_err(|_| internal())?;
    let view = resource_view(&db, &id, now_ms()?)?
        .ok_or(Error(StatusCode::NOT_FOUND, "resource_not_found"))?;
    Ok(Json(view))
}
async fn list_resources(State(store): State<Store>) -> ApiResult<Json<Vec<ResourceView>>> {
    let db = store.0.lock().map_err(|_| internal())?;
    let now = now_ms()?;
    let mut stmt = db.prepare("SELECT id FROM resources ORDER BY id")?;
    let ids: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let views = ids
        .iter()
        .map(|id| resource_view(&db, id, now))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(views.into_iter().flatten().collect()))
}

async fn acquire(
    State(store): State<Store>,
    RoutePath(id): RoutePath<String>,
    Json(req): Json<AcquireRequest>,
) -> ApiResult<Response> {
    if !valid_label(&req.holder) || req.purpose.as_deref().is_some_and(|p| !valid_label(p)) {
        return Err(Error(StatusCode::BAD_REQUEST, "invalid_label"));
    }
    let mut db = store.0.lock().map_err(|_| internal())?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = now_ms()?;
    let expires_at_ms = expiration(now, req.ttl_seconds)?;
    let view =
        resource_view(&tx, &id, now)?.ok_or(Error(StatusCode::NOT_FOUND, "resource_not_found"))?;
    if let Some(lease) = view.lease {
        return Ok((StatusCode::CONFLICT, Json(lease)).into_response());
    }
    let lease_id = Uuid::new_v4().to_string();
    tx.execute("INSERT INTO leases(resource_id, lease_id, holder, purpose, expires_at_ms) VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT(resource_id) DO UPDATE SET lease_id=excluded.lease_id, holder=excluded.holder, purpose=excluded.purpose, expires_at_ms=excluded.expires_at_ms",
        params![id, lease_id, req.holder, req.purpose, expires_at_ms])?;
    tx.commit()?;
    Ok((
        StatusCode::CREATED,
        Json(LeaseGranted {
            lease_id,
            expires_at_ms,
        }),
    )
        .into_response())
}
async fn renew(
    State(store): State<Store>,
    RoutePath((id, lease_id)): RoutePath<(String, String)>,
    Json(req): Json<RenewRequest>,
) -> ApiResult<Json<LeaseGranted>> {
    let mut db = store.0.lock().map_err(|_| internal())?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = now_ms()?;
    let requested = expiration(now, req.ttl_seconds)?;
    let existing: Option<i64> = tx.query_row("SELECT expires_at_ms FROM leases WHERE resource_id=?1 AND lease_id=?2 AND expires_at_ms>?3", params![id, lease_id, now], |r| r.get(0)).optional()?;
    let old = existing.ok_or(Error(StatusCode::CONFLICT, "lease_inactive"))?;
    // Renewal never shortens an existing lease; TTL is measured from server time.
    let expires_at_ms = old.max(requested);
    tx.execute(
        "UPDATE leases SET expires_at_ms=?1 WHERE resource_id=?2 AND lease_id=?3",
        params![expires_at_ms, id, lease_id],
    )?;
    tx.commit()?;
    Ok(Json(LeaseGranted {
        lease_id,
        expires_at_ms,
    }))
}
async fn release(
    State(store): State<Store>,
    RoutePath((id, lease_id)): RoutePath<(String, String)>,
) -> ApiResult<StatusCode> {
    let mut db = store.0.lock().map_err(|_| internal())?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = now_ms()?;
    let deleted = tx.execute(
        "DELETE FROM leases WHERE resource_id=?1 AND lease_id=?2 AND expires_at_ms>?3",
        params![id, lease_id, now],
    )?;
    if deleted == 0 {
        return Err(Error(StatusCode::CONFLICT, "lease_inactive"));
    }
    tx.commit()?;
    Ok(StatusCode::NO_CONTENT)
}
