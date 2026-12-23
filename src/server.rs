use crate::{
    library,
    narration::Narrator,
    store::{Bookmark, Config, Progress, Pronunciation, Store},
    text,
};
use anyhow::Result;
use argon2::{
    password_hash::{PasswordHash, SaltString},
    Argon2, PasswordHasher, PasswordVerifier,
};
use axum::{
    extract::{Path, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct AppState {
    pub config: Config,
    pub store: Store,
    pub narrator: Narrator,
    pub password_hash: String,
    pub login_attempts: Arc<Mutex<Vec<i64>>>,
}
pub struct ApiError(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":self.0.to_string()})),
        )
            .into_response()
    }
}
type Api<T> = std::result::Result<T, ApiError>;
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Api<T> {
    Ok(tokio::task::spawn_blocking(f)
        .await
        .map_err(anyhow::Error::from)??)
}
pub fn router(s: AppState) -> Router {
    let protected = Router::new()
        .route("/status", get(status))
        .route("/books", get(books))
        .route("/link", post(link))
        .route("/books/{id}/cover", get(cover))
        .route("/books/{id}/document", get(document))
        .route("/books/{id}/progress", get(progress).put(save_progress))
        .route("/books/{id}/clip/{index}", get(clip))
        .route("/books/{id}/export", post(export))
        .route("/exports/{id}", get(download))
        .route("/audio/{key}", get(audio))
        .route("/voices", get(voices))
        .route("/preview", post(preview))
        .route("/bookmarks", get(bookmarks).post(save_bookmark))
        .route("/bookmarks/{id}", delete(delete_bookmark))
        .route("/dictionary", get(dictionary).post(save_pronunciation))
        .route("/dictionary/{id}", delete(delete_pronunciation))
        .route("/jobs", get(jobs).post(enqueue))
        .route("/jobs/{id}", put(job_action))
        .route("/logout", post(logout))
        .layer(middleware::from_fn_with_state(s.clone(), authorize));
    Router::new()
        .nest("/api", protected)
        .route("/api/login", post(login))
        .route("/health", get(|| async { "ok" }))
        .route(
            "/",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    include_str!("../web/index.html"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript")],
                    include_str!("../web/app.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css")],
                    include_str!("../web/style.css"),
                )
            }),
        )
        .route(
            "/manifest.json",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "application/manifest+json")],
                    include_str!("../web/manifest.json"),
                )
            }),
        )
        .route(
            "/sw.js",
            get(|| async {
                (
                    [
                        (header::CONTENT_TYPE, "text/javascript"),
                        (header::CACHE_CONTROL, "no-cache"),
                    ],
                    include_str!("../web/sw.js"),
                )
            }),
        )
        .route(
            "/icon.svg",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../web/icon.svg"),
                )
            }),
        )
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(security_headers))
        .with_state(s)
}
async fn security_headers(req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    r.headers_mut()
        .insert("x-content-type-options", "nosniff".parse().unwrap());
    r.headers_mut()
        .insert("referrer-policy", "same-origin".parse().unwrap());
    r.headers_mut().insert("content-security-policy","default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'".parse().unwrap());
    r
}
fn token(h: &HeaderMap) -> Option<String> {
    h.get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|s| {
            s.trim()
                .strip_prefix("shelf_session=")
                .map(|s| hex::encode(Sha256::digest(s.as_bytes())))
        })
}
async fn authorize(State(s): State<AppState>, req: Request, next: Next) -> Response {
    if !["GET", "HEAD", "OPTIONS"].contains(&req.method().as_str()) {
        if let Some(origin) = req
            .headers()
            .get(header::ORIGIN)
            .and_then(|v| v.to_str().ok())
        {
            let allowed = url::Url::parse(origin).ok().and_then(|u| {
                Some(format!(
                    "{}{}",
                    u.host_str()?,
                    u.port().map(|p| format!(":{p}")).unwrap_or_default()
                ))
            }) == req
                .headers()
                .get(header::HOST)
                .and_then(|h| h.to_str().ok())
                .map(String::from);
            if !allowed {
                return StatusCode::FORBIDDEN.into_response();
            }
        }
    }
    let valid = token(req.headers())
        .map(|t| {
            s.store
                .0
                .lock()
                .unwrap()
                .query_row("SELECT expires FROM sessions WHERE token=?1", [t], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap_or(0)
                > crate::store::now()
        })
        .unwrap_or(false);
    if !valid {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"Please sign in"})),
        )
            .into_response();
    }
    next.run(req).await
}
#[derive(Deserialize)]
struct Login {
    password: String,
}
async fn login(State(s): State<AppState>, Json(p): Json<Login>) -> Response {
    {
        let mut a = s.login_attempts.lock().unwrap();
        a.retain(|t| crate::store::now() - *t < 60);
        if a.len() >= 10 {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({"error":"Too many attempts. Try again in a minute."})),
            )
                .into_response();
        }
        a.push(crate::store::now());
    }
    let hash = s.password_hash.clone();
    let valid = tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash)
            .map(|h| {
                Argon2::default()
                    .verify_password(p.password.as_bytes(), &h)
                    .is_ok()
            })
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false);
    if !valid {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"Incorrect password"})),
        )
            .into_response();
    }
    let raw = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let hash = hex::encode(Sha256::digest(raw.as_bytes()));
    let result = s.store.0.lock().unwrap().execute(
        "INSERT INTO sessions VALUES(?1,?2)",
        rusqlite::params![hash, crate::store::now() + 30 * 86400],
    );
    if result.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let secure = if std::env::var("COOKIE_SECURE").unwrap_or_else(|_| "false".into()) == "true" {
        "; Secure"
    } else {
        ""
    };
    (
        [(
            header::SET_COOKIE,
            format!(
                "shelf_session={raw}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000{secure}"
            ),
        )],
        Json(json!({"ok":true})),
    )
        .into_response()
}
async fn logout(State(s): State<AppState>, h: HeaderMap) -> Api<Response> {
    if let Some(t) = token(&h) {
        s.store
            .0
            .lock()
            .unwrap()
            .execute("DELETE FROM sessions WHERE token=?1", [t])?;
    }
    Ok((
        [(
            header::SET_COOKIE,
            "shelf_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
        )],
        Json(json!({"ok":true})),
    )
        .into_response())
}
async fn status(State(s): State<AppState>) -> Json<Value> {
    Json(
        json!({"library_configured":!s.config.library.is_empty(),"content_server":s.config.content_server,"cache_gb":s.config.cache_gb,"engine":"Local ONNX narration"}),
    )
}
async fn books(State(s): State<AppState>) -> Api<Json<Value>> {
    let data = blocking(move || {
        Ok(library::books(&s.config, &s.store)?
            .into_iter()
            .map(|b| json!({"progress":s.store.progress(b.id),"book":b}))
            .collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(json!(data)))
}
#[derive(Deserialize)]
struct Link {
    url: String,
}
async fn link(State(s): State<AppState>, Json(l): Json<Link>) -> Api<Json<Value>> {
    let id = library::link_id(&s.config.content_server, &l.url)?;
    let s2 = s.clone();
    blocking(move || library::book(&s2.config, &s2.store, id)).await?;
    Ok(Json(json!({"id":id})))
}
async fn cover(State(s): State<AppState>, Path(id): Path<i64>) -> Api<Response> {
    let root = s.config.library.clone();
    let b = blocking(move || library::book(&s.config, &s.store, id)).await?;
    if !b.has_cover {
        return Err(anyhow::anyhow!("No cover").into());
    }
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "private, max-age=3600"),
        ],
        tokio::fs::read(library::safe_join(
            std::path::Path::new(&root),
            &b.folder.join("cover.jpg"),
        )?)
        .await?,
    )
        .into_response())
}
#[derive(Deserialize, Default)]
struct AudioQuery {
    voice: Option<String>,
    footnotes: Option<bool>,
}
async fn document(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<AudioQuery>,
) -> Api<Json<text::Document>> {
    Ok(Json(
        blocking(move || Ok((*s.narrator.document(id, q.footnotes.unwrap_or(false))?).clone()))
            .await?,
    ))
}
async fn progress(State(s): State<AppState>, Path(id): Path<i64>) -> Json<Progress> {
    Json(s.store.progress(id))
}
async fn save_progress(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(p): Json<Progress>,
) -> Api<Json<Value>> {
    s.store.save_progress(id, &p)?;
    Ok(Json(json!({"ok":true})))
}
async fn voices(State(s): State<AppState>) -> Api<Json<Value>> {
    Ok(Json(json!(
        blocking(move || s.narrator.engine.voices()).await?
    )))
}
async fn clip(
    State(s): State<AppState>,
    Path((id, index)): Path<(i64, usize)>,
    Query(q): Query<AudioQuery>,
) -> Api<Json<Value>> {
    let v = q.voice.unwrap_or_else(|| "bf_emma".into());
    Ok(Json(json!(
        blocking(move || s
            .narrator
            .book_clip(id, index, &v, q.footnotes.unwrap_or(false)))
        .await?
    )))
}
/// Parses a single `Range: bytes=…` value against a file of `len` bytes.
/// `None` means the header should be ignored; `Some(Err(()))` means not satisfiable.
fn byte_range(value: &str, len: u64) -> Option<std::result::Result<(u64, u64), ()>> {
    let spec = value.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None; // several ranges: just send the whole file
    }
    let (from, to) = spec.split_once('-')?;
    let (start, end) = if from.is_empty() {
        let n: u64 = to.parse().ok()?;
        if n == 0 {
            return Some(Err(()));
        }
        (len.saturating_sub(n), len.saturating_sub(1))
    } else {
        let start: u64 = from.parse().ok()?;
        let end = if to.is_empty() { len.saturating_sub(1) } else { to.parse::<u64>().ok()?.min(len.saturating_sub(1)) };
        (start, end)
    };
    if len == 0 || start >= len || start > end {
        return Some(Err(()));
    }
    Some(Ok((start, end)))
}
// Phones (iPhone Safari above all) refuse to play audio from a server that cannot answer
// byte-range requests, so this answers `Range` with 206 and advertises `Accept-Ranges`.
async fn audio(
    State(s): State<AppState>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Api<Response> {
    if key.len() != 64 || !key.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(anyhow::anyhow!("Invalid audio key").into());
    }
    let bytes = tokio::fs::read(s.config.cache.join(format!("{key}.wav"))).await?;
    let len = bytes.len() as u64;
    let common = |r: axum::http::response::Builder| {
        r.header(header::CONTENT_TYPE, "audio/wav")
            .header(header::CACHE_CONTROL, "private, max-age=86400")
            .header(header::ACCEPT_RANGES, "bytes")
    };
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| byte_range(v, len));
    let response = match range {
        Some(Ok((start, end))) => common(Response::builder().status(StatusCode::PARTIAL_CONTENT))
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"))
            .header(header::CONTENT_LENGTH, end - start + 1)
            .body(axum::body::Body::from(bytes[start as usize..=end as usize].to_vec())),
        Some(Err(())) => Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{len}"))
            .body(axum::body::Body::empty()),
        None => common(Response::builder().status(StatusCode::OK))
            .header(header::CONTENT_LENGTH, len)
            .body(axum::body::Body::from(bytes)),
    };
    Ok(response.map_err(anyhow::Error::from)?)
}
#[derive(Deserialize)]
struct Preview {
    text: String,
    voice: String,
    #[serde(default)]
    book: i64,
}
async fn preview(State(s): State<AppState>, Json(p): Json<Preview>) -> Api<Json<Value>> {
    Ok(Json(json!(
        blocking(move || s.narrator.preview(&p.text, &p.voice, p.book)).await?
    )))
}
#[derive(Deserialize)]
struct BookQuery {
    book: Option<i64>,
}
async fn bookmarks(State(s): State<AppState>, Query(q): Query<BookQuery>) -> Api<Json<Value>> {
    Ok(Json(json!(s.store.bookmarks(q.book)?)))
}
async fn save_bookmark(State(s): State<AppState>, Json(mut b): Json<Bookmark>) -> Api<Json<Value>> {
    if b.id.is_empty() {
        b.id = uuid::Uuid::new_v4().to_string();
    }
    s.store.bookmark(&b)?;
    Ok(Json(json!(b)))
}
async fn delete_bookmark(State(s): State<AppState>, Path(id): Path<String>) -> Api<Json<Value>> {
    s.store.delete_bookmark(&id)?;
    Ok(Json(json!({"ok":true})))
}
async fn dictionary(State(s): State<AppState>, Query(q): Query<BookQuery>) -> Api<Json<Value>> {
    Ok(Json(json!(s.store.dictionary(q.book.unwrap_or(0))?)))
}
async fn save_pronunciation(
    State(s): State<AppState>,
    Json(mut p): Json<Pronunciation>,
) -> Api<Json<Value>> {
    if p.id.is_empty() {
        p.id = uuid::Uuid::new_v4().to_string();
    }
    s.store.pronunciation(&p)?;
    Ok(Json(json!(p)))
}
async fn delete_pronunciation(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> Api<Json<Value>> {
    s.store.delete_pronunciation(&id)?;
    Ok(Json(json!({"ok":true})))
}
async fn jobs(State(s): State<AppState>) -> Api<Json<Value>> {
    Ok(Json(json!(s.store.jobs()?)))
}
#[derive(Deserialize)]
struct Enqueue {
    book: i64,
    voice: String,
    #[serde(default)]
    footnotes: bool,
}
async fn enqueue(State(s): State<AppState>, Json(p): Json<Enqueue>) -> Api<Json<Value>> {
    blocking(move || s.narrator.enqueue(p.book, &p.voice, p.footnotes)).await?;
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
struct Action {
    action: String,
}
async fn job_action(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(a): Json<Action>,
) -> Api<Json<Value>> {
    let mut j = s
        .store
        .jobs()?
        .into_iter()
        .find(|j| j.book == id)
        .ok_or_else(|| anyhow::anyhow!("Job not found"))?;
    j.status = match a.action.as_str() {
        "pause" => "paused",
        "resume" => "queued",
        "cancel" => "cancelled",
        _ => return Err(anyhow::anyhow!("Invalid queue action").into()),
    }
    .into();
    s.store.job(&j)?;
    Ok(Json(json!({"ok":true})))
}
async fn export(
    State(s): State<AppState>,
    Path(id): Path<i64>,
    Json(q): Json<AudioQuery>,
) -> Api<Json<Value>> {
    let path = blocking(move || {
        s.narrator.export(
            id,
            &q.voice.unwrap_or_else(|| "bf_emma".into()),
            q.footnotes.unwrap_or(false),
        )
    })
    .await?;
    let id = path
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy();
    Ok(Json(json!({"url":format!("/api/exports/{id}")})))
}
async fn download(State(s): State<AppState>, Path(id): Path<String>) -> Api<Response> {
    uuid::Uuid::parse_str(&id).map_err(anyhow::Error::from)?;
    let file =
        tokio::fs::File::open(s.config.data.join("exports").join(id).join("audiobook.m4b")).await?;
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok((
        [
            (header::CONTENT_TYPE, "audio/mp4"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=Shelf-Reader.m4b",
            ),
        ],
        body,
    )
        .into_response())
}
pub async fn run() -> Result<()> {
    let config = Config::load();
    let store = Store::open(&config)?;
    let narrator = Narrator::new(config.clone(), store.clone());
    let hash = if let Ok(hash) = std::env::var("PASSWORD_HASH") {
        hash
    } else if !config.password_hash.is_empty() && std::env::var("SHELF_PASSWORD").is_err() {
        config.password_hash.clone()
    } else {
        let password = std::env::var("SHELF_PASSWORD")
            .context("Set SHELF_PASSWORD (12 or more characters) before starting the server")?;
        anyhow::ensure!(
            password.chars().count() >= 12,
            "SHELF_PASSWORD must have at least 12 characters"
        );
        Argon2::default()
            .hash_password(
                password.as_bytes(),
                &SaltString::generate(&mut rand::rngs::OsRng),
            )
            .map_err(|e| anyhow::anyhow!(e.to_string()))?
            .to_string()
    };
    serve(config, store, narrator, hash).await
}
pub async fn serve(config: Config, store: Store, narrator: Narrator, hash: String) -> Result<()> {
    PasswordHash::new(&hash).map_err(|e| anyhow::anyhow!("Invalid PASSWORD_HASH: {e}"))?;
    let worker = narrator.clone();
    tokio::spawn(async move {
        loop {
            let w = worker.clone();
            let _ = tokio::task::spawn_blocking(move || w.work_once()).await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    });
    let port = config.port;
    let s = AppState {
        config,
        store,
        narrator,
        password_hash: hash,
        login_attempts: Arc::new(Mutex::new(vec![])),
    };
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    println!("Shelf Reader listening on port {port}");
    axum::serve(listener, router(s))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
use anyhow::Context;
