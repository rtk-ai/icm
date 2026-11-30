//! Agent Memory Leaderboard API for `icm serve --http` (`[http] aml = true`).
//!
//! The leaderboard (agentmemories.ai) calls two routes of a memory system
//! and does the answering and scoring itself:
//!
//! - `POST /aml/add` `{request_id, messages: [{role, timestamp, content}],
//!   user_id, session_id}`: each message becomes one memory, dated by its
//!   timestamp (Unix milliseconds) and prefixed with that date and the
//!   role, so the answering model can order events in time;
//! - `POST /aml/search` `{query, options?, user_id, top_k}`: a v2 recall of
//!   that user's memories, the multiple-choice `options` ranked as extra
//!   queries and fused with the question; `{data: [{id, content, score,
//!   created_at}]}`, at most `top_k`.
//!
//! `user_id` is the only isolation key, so each one gets its own SQLite
//! database in `[http] aml_dir` (named by a hash of the id): one user's
//! memories never crowd another's out of the candidates, and the server's
//! own memory store is never touched. The embedding work runs on blocking
//! threads so the server keeps answering while a large batch is added.
//!
//! Limits: at most `[http] aml_max_users` databases (403 past it), a
//! `user_id` of at most 256 bytes with no control characters, and an
//! `/aml/add` body of at most `[http] aml_max_body_mb`. Every error on
//! `/aml/*` is `{"success": false, "error": "..."}`, the 401, 408, 413,
//! 422 and 503 of axum and of the server's layers included; an internal
//! error is logged on stderr and answered without its detail.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::post,
};
use chrono::{DateTime, TimeZone, Utc};
use icm_core::{Embedder, Importance, Memory, MemoryStore};
use icm_store::{RecallRequest, Store};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

/// Databases kept open at once; the others are reopened on demand.
const MAX_OPEN: usize = 64;

/// Longest memory a message becomes; a longer message is split.
const CHUNK_BYTES: usize = 60 * 1024;

/// Most results a search returns (the leaderboard asks for 100).
const MAX_TOP_K: usize = 100;

/// Most multiple-choice options ranked as extra queries.
const MAX_OPTIONS: usize = 7;

/// Longest `user_id`, in bytes.
const MAX_USER_ID: usize = 256;

/// `[http] aml`: where the databases go and how far they may grow.
pub struct AmlOptions {
    pub dir: PathBuf,
    /// Most user databases in `dir`.
    pub max_users: usize,
    /// Largest `/aml/add` body.
    pub max_body_bytes: usize,
}

/// A store and when it was last handed out, for LRU eviction.
struct Slot {
    store: Arc<Mutex<Store>>,
    used: u64,
}

/// The databases open now, and how many exist in the directory.
struct Open {
    slots: HashMap<String, Slot>,
    tick: u64,
    users: usize,
}

/// An `/aml/add` for a new user past `[http] aml_max_users`.
#[derive(Debug)]
struct TooManyUsers(usize);

impl std::fmt::Display for TooManyUsers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "user limit reached: this server holds at most {} user databases ([http] aml_max_users)",
            self.0
        )
    }
}

impl std::error::Error for TooManyUsers {}

/// One database per `user_id`, opened lazily.
#[derive(Clone)]
pub struct AmlStores {
    dir: PathBuf,
    dims: usize,
    max_users: usize,
    embedder: Option<Arc<dyn Embedder + Send + Sync>>,
    open: Arc<Mutex<Open>>,
}

impl AmlStores {
    pub fn new(
        dir: PathBuf,
        dims: usize,
        embedder: Option<Arc<dyn Embedder + Send + Sync>>,
        max_users: usize,
    ) -> Result<Self> {
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        // The databases of earlier runs count toward the limit.
        let users = std::fs::read_dir(&dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "db"))
            .count();
        Ok(Self {
            dir,
            dims,
            max_users,
            embedder,
            open: Arc::new(Mutex::new(Open {
                slots: HashMap::new(),
                tick: 0,
                users,
            })),
        })
    }

    /// The database file of `user_id`: a hash, so any id is a safe name
    /// and two ids never share one.
    fn file_of(&self, user_id: &str) -> PathBuf {
        let hash = icm_core::to_hex(&Sha256::digest(user_id.as_bytes()));
        self.dir.join(format!("{}.db", &hash[..32]))
    }

    /// The store of `user_id`. `create` false: `None` when it has none yet;
    /// true: a `TooManyUsers` error when a new one would pass the limit.
    ///
    /// Each file has at most one open `Store`: the map hands out clones of
    /// it, and only a store nobody else holds is evicted (all under the map
    /// lock), so a request still using one never sees a second handle
    /// opened on the same file.
    fn store(&self, user_id: &str, create: bool) -> Result<Option<Arc<Mutex<Store>>>> {
        let mut open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        open.tick += 1;
        let tick = open.tick;
        if let Some(slot) = open.slots.get_mut(user_id) {
            slot.used = tick;
            return Ok(Some(slot.store.clone()));
        }
        let path = self.file_of(user_id);
        let exists = path.exists();
        if !exists {
            if !create {
                return Ok(None);
            }
            if open.users >= self.max_users {
                return Err(TooManyUsers(self.max_users).into());
            }
        }
        if open.slots.len() >= MAX_OPEN {
            // The least recently used idle one; when all are in use the map
            // grows past MAX_OPEN until they are released (it is bounded by
            // `[http] max_concurrent`).
            let idle = open
                .slots
                .iter()
                .filter(|(_, s)| Arc::strong_count(&s.store) == 1)
                .min_by_key(|(_, s)| s.used)
                .map(|(k, _)| k.clone());
            if let Some(key) = idle {
                open.slots.remove(&key);
            }
        }
        let store = Arc::new(Mutex::new(
            Store::with_dims(&path, self.dims)
                .with_context(|| format!("opening {}", path.display()))?,
        ));
        if !exists {
            open.users += 1;
        }
        open.slots.insert(
            user_id.to_string(),
            Slot {
                store: store.clone(),
                used: tick,
            },
        );
        Ok(Some(store))
    }

    fn embedder(&self) -> Option<&dyn Embedder> {
        self.embedder.as_deref().map(|e| e as &dyn Embedder)
    }
}

#[derive(Debug, Deserialize)]
pub struct AddReq {
    #[serde(default)]
    request_id: String,
    messages: Vec<Message>,
    user_id: String,
    #[serde(default)]
    session_id: String,
}

#[derive(Debug, Deserialize)]
struct Message {
    #[serde(default)]
    role: String,
    /// Unix milliseconds.
    #[serde(default)]
    timestamp: Option<i64>,
    content: String,
}

#[derive(Debug, Deserialize)]
pub struct SearchReq {
    query: String,
    #[serde(default)]
    options: Vec<String>,
    user_id: String,
    #[serde(default)]
    top_k: Option<usize>,
}

/// The `/aml/*` routes, a `/aml/add` body of at most `max_body` bytes.
pub fn router<S: Clone + Send + Sync + 'static>(stores: AmlStores, max_body: usize) -> Router<S> {
    Router::new()
        .route(
            "/aml/add",
            post(handle_add).layer(DefaultBodyLimit::max(max_body)),
        )
        .route("/aml/search", post(handle_search))
        .with_state(stores)
}

fn error(status: StatusCode, msg: impl std::fmt::Display) -> Response {
    (
        status,
        Json(json!({"success": false, "error": msg.to_string()})),
    )
        .into_response()
}

/// A failed request: the user limit is the caller's (403); anything else
/// is logged here, with its detail (file paths), and answered generically.
fn failure(route: &str, e: &anyhow::Error) -> Response {
    if let Some(limit) = e.downcast_ref::<TooManyUsers>() {
        return error(StatusCode::FORBIDDEN, limit);
    }
    eprintln!("[icm http] {route}: {e:#}");
    error(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
}

/// Why `user_id` is refused, if it is.
fn check_user_id(user_id: &str) -> Option<&'static str> {
    if user_id.trim().is_empty() {
        Some("user_id is required")
    } else if user_id.len() > MAX_USER_ID {
        Some("user_id is longer than 256 bytes")
    } else if user_id.chars().any(char::is_control) {
        Some("user_id has control characters")
    } else {
        None
    }
}

/// Middleware: an error on `/aml/*` that is not JSON yet (axum's 413/422
/// rejections, the 401/408/503 of the server's layers) becomes
/// `{"success": false, "error": <its text>}`, same status.
pub async fn json_errors(request: Request, next: Next) -> Response {
    let aml = request.uri().path().starts_with("/aml/");
    let resp = next.run(request).await;
    let status = resp.status();
    if !aml || !(status.is_client_error() || status.is_server_error()) {
        return resp;
    }
    let is_json = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if is_json {
        return resp;
    }
    let text = axum::body::to_bytes(resp.into_body(), 16 * 1024)
        .await
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default();
    let msg = if text.is_empty() {
        status.canonical_reason().unwrap_or("error").to_string()
    } else {
        text
    };
    error(status, msg)
}

/// The memories one message becomes: `[date] role: text`, split when
/// longer than a memory may be.
fn memories_of(msg: &Message, session_id: &str) -> Vec<Memory> {
    let at: Option<DateTime<Utc>> = msg
        .timestamp
        .and_then(|ms| Utc.timestamp_millis_opt(ms).single());
    let date = at.map_or(String::new(), |t| {
        format!("[{}] ", t.format("%Y-%m-%d %H:%M"))
    });
    let role = if msg.role.is_empty() {
        "user"
    } else {
        &msg.role
    };
    let mut out = Vec::new();
    let mut rest = msg.content.trim();
    while !rest.is_empty() {
        let mut cut = rest.len().min(CHUNK_BYTES);
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let (part, tail) = rest.split_at(cut);
        rest = tail;
        let mut m = Memory::new(
            "aml".into(),
            format!("{date}{role}: {part}"),
            Importance::Medium,
        );
        if let Some(t) = at {
            m.created_at = t;
        }
        if !session_id.is_empty() {
            m.keywords = vec![session_id.to_string()];
        }
        out.push(m);
    }
    out
}

/// `POST /aml/add`: 200 once every message is stored and searchable.
pub async fn handle_add(State(stores): State<AmlStores>, Json(req): Json<AddReq>) -> Response {
    if let Some(why) = check_user_id(&req.user_id) {
        return error(StatusCode::BAD_REQUEST, why);
    }
    let echo = json!({
        "success": true,
        "request_id": req.request_id,
        "user_id": req.user_id,
        "session_id": req.session_id,
    });
    let done = tokio::task::spawn_blocking(move || -> Result<()> {
        // First, so a user past the limit costs no embedding work.
        let Some(store) = stores.store(&req.user_id, true)? else {
            return Ok(());
        };
        let mut memories: Vec<Memory> = req
            .messages
            .iter()
            .flat_map(|m| memories_of(m, &req.session_id))
            .collect();
        if let Some(emb) = stores.embedder() {
            for m in &mut memories {
                m.embedding = Some(emb.embed(&m.summary)?);
            }
        }
        let store = store.lock().unwrap_or_else(|p| p.into_inner());
        for m in memories {
            store.store(m)?;
        }
        Ok(())
    })
    .await;
    match done {
        Ok(Ok(())) => Json(echo).into_response(),
        Ok(Err(e)) => failure("/aml/add", &e),
        Err(e) => failure("/aml/add", &e.into()),
    }
}

/// `POST /aml/search`: the user's memories best matching the question.
pub async fn handle_search(
    State(stores): State<AmlStores>,
    Json(req): Json<SearchReq>,
) -> Response {
    if req.query.trim().is_empty() {
        return error(StatusCode::BAD_REQUEST, "query is required");
    }
    if let Some(why) = check_user_id(&req.user_id) {
        return error(StatusCode::BAD_REQUEST, why);
    }
    let found = tokio::task::spawn_blocking(move || -> Result<Vec<serde_json::Value>> {
        let Some(store) = stores.store(&req.user_id, false)? else {
            return Ok(Vec::new());
        };
        let options: Vec<&str> = req
            .options
            .iter()
            .map(|o| o.trim())
            .filter(|o| !o.is_empty())
            .take(MAX_OPTIONS)
            .collect();
        let request = RecallRequest {
            query: &req.query,
            limit: req.top_k.unwrap_or(10).clamp(1, MAX_TOP_K),
            max_tokens: None,
            topic: None,
            keyword: None,
            project: None,
            now: None,
            expand_neighbors: false,
        };
        let store = store.lock().unwrap_or_else(|p| p.into_inner());
        let outcome =
            request.run_many_read_only(&options, &store, stores.embedder(), &|_, _, _| 0)?;
        Ok(outcome
            .hits
            .into_iter()
            .map(|h| {
                json!({
                    "id": h.memory.id,
                    "content": h.memory.summary,
                    "score": h.score,
                    "created_at": h.memory.created_at.to_rfc3339(),
                })
            })
            .collect())
    })
    .await;
    match found {
        Ok(Ok(data)) => Json(json!({ "data": data })).into_response(),
        Ok(Err(e)) => failure("/aml/search", &e),
        Err(e) => failure("/aml/search", &e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stores(name: &str) -> (AmlStores, PathBuf) {
        let dir = std::env::temp_dir().join(format!("icm-aml-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (AmlStores::new(dir.clone(), 384, None, 100).unwrap(), dir)
    }

    async fn json_of(resp: Response) -> (StatusCode, serde_json::Value) {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    fn add(user: &str, texts: &[&str]) -> AddReq {
        serde_json::from_value(json!({
            "request_id": "r1",
            "user_id": user,
            "session_id": "s1",
            "messages": texts.iter().enumerate().map(|(i, t)| json!({
                "role": "user", "timestamp": 1_704_067_200_000i64 + i as i64 * 60_000, "content": t
            })).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn search(user: &str, query: &str) -> SearchReq {
        serde_json::from_value(json!({"query": query, "user_id": user, "top_k": 100})).unwrap()
    }

    #[tokio::test]
    async fn added_messages_come_back_for_their_user_only() {
        let (s, dir) = stores("iso");
        let (status, body) = json_of(
            handle_add(
                State(s.clone()),
                Json(add(
                    "eval:r:locomo:conv-1",
                    &["Caroline adopted a dog named Rex"],
                )),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["success"], true);
        assert_eq!(body["session_id"], "s1");
        // A user whose id contains the first one shares nothing with it.
        handle_add(
            State(s.clone()),
            Json(add("eval:r:locomo:conv-10", &["Melanie paints sunsets"])),
        )
        .await;

        let (_, found) = json_of(
            handle_search(
                State(s.clone()),
                Json(search("eval:r:locomo:conv-1", "dog")),
            )
            .await,
        )
        .await;
        let data = found["data"].as_array().unwrap();
        assert_eq!(data.len(), 1, "{found}");
        let content = data[0]["content"].as_str().unwrap();
        assert!(
            content.starts_with("[2024-01-01 00:00] user: Caroline"),
            "{content}"
        );
        assert!(
            data[0]["created_at"]
                .as_str()
                .unwrap()
                .starts_with("2024-01-01")
        );

        let (_, other) = json_of(
            handle_search(
                State(s.clone()),
                Json(search("eval:r:locomo:conv-10", "dog")),
            )
            .await,
        )
        .await;
        assert!(
            other["data"]
                .as_array()
                .unwrap()
                .iter()
                .all(|d| !d["content"].as_str().unwrap().contains("Caroline")),
            "{other}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_unknown_user_has_no_memories_and_no_database() {
        let (s, dir) = stores("none");
        let (status, body) =
            json_of(handle_search(State(s.clone()), Json(search("nobody", "anything"))).await)
                .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"], json!([]));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_message_is_split_and_dated() {
        let msg = Message {
            role: "assistant".into(),
            timestamp: Some(1_704_067_200_000),
            content: "é".repeat(CHUNK_BYTES),
        };
        let parts = memories_of(&msg, "s");
        assert_eq!(parts.len(), 2);
        assert!(
            parts[0]
                .summary
                .starts_with("[2024-01-01 00:00] assistant: ")
        );
        assert_eq!(parts[0].keywords, vec!["s".to_string()]);
        let empty = Message {
            role: String::new(),
            timestamp: None,
            content: "  ".into(),
        };
        assert!(memories_of(&empty, "").is_empty());
    }

    #[test]
    fn user_ids_map_to_distinct_safe_files() {
        let (s, dir) = stores("names");
        let a = s.file_of("../../etc/passwd");
        assert_eq!(a.parent().unwrap(), dir);
        assert_ne!(s.file_of("conv-1"), s.file_of("conv-10"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn new_users_past_the_limit_get_403_and_known_ones_still_work() {
        let (_, dir) = stores("quota");
        let s = AmlStores::new(dir.clone(), 384, None, 2).unwrap();
        for user in ["u1", "u2"] {
            let resp = handle_add(State(s.clone()), Json(add(user, &["hello"]))).await;
            assert_eq!(resp.status(), StatusCode::OK);
        }
        let (status, body) =
            json_of(handle_add(State(s.clone()), Json(add("u3", &["hello"]))).await).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["success"], false);
        assert!(
            body["error"].as_str().unwrap().contains("aml_max_users"),
            "{body}"
        );
        assert!(!s.file_of("u3").exists());
        let resp = handle_add(State(s.clone()), Json(add("u1", &["again"]))).await;
        assert_eq!(resp.status(), StatusCode::OK);

        // A restart counts the databases already on disk.
        let again = AmlStores::new(dir.clone(), 384, None, 2).unwrap();
        let resp = handle_add(State(again), Json(add("u4", &["hello"]))).await;
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bad_user_ids_are_refused() {
        let (s, dir) = stores("ids");
        for user in [
            "x".repeat(MAX_USER_ID + 1),
            "a
b"
            .to_string(),
            " ".into(),
        ] {
            let (status, body) =
                json_of(handle_add(State(s.clone()), Json(add(&user, &["hello"]))).await).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{user:?}");
            assert_eq!(body["success"], false);
        }
        assert!(check_user_id(&"x".repeat(MAX_USER_ID)).is_none());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_store_in_use_is_never_evicted_nor_opened_twice() {
        let (_, dir) = stores("evict");
        let s = AmlStores::new(dir.clone(), 384, None, 1000).unwrap();
        let held = s.store("held", true).unwrap().unwrap();
        for i in 0..MAX_OPEN + 8 {
            s.store(&format!("u{i}"), true).unwrap();
        }
        let open = s.open.lock().unwrap();
        assert!(open.slots.len() <= MAX_OPEN, "{}", open.slots.len());
        drop(open);
        let again = s.store("held", false).unwrap().unwrap();
        assert!(Arc::ptr_eq(&held, &again));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_internal_error_hides_its_detail() {
        let (s, dir) = stores("hide");
        // A directory where the database file should be: opening it fails.
        std::fs::create_dir_all(s.file_of("u1")).unwrap();
        let (status, body) =
            json_of(handle_add(State(s.clone()), Json(add("u1", &["hello"]))).await).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(body, json!({"success": false, "error": "internal error"}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn rejections_are_json_and_the_add_body_limit_applies() {
        use tower::ServiceExt;
        let (s, dir) = stores("reject");
        let app: Router = router(s, 1024).layer(axum::middleware::from_fn(json_errors));
        let post = |uri: &str, body: String| {
            axum::http::Request::post(uri)
                .header(header::CONTENT_TYPE, "application/json")
                .body(axum::body::Body::from(body))
                .unwrap()
        };
        let big = serde_json::to_string(&json!({
            "user_id": "u", "messages": [{"content": "x".repeat(2048)}]
        }))
        .unwrap();
        let cases = [
            (post("/aml/add", big), StatusCode::PAYLOAD_TOO_LARGE),
            (post("/aml/add", "{".into()), StatusCode::BAD_REQUEST),
            (
                post("/aml/search", r#"{"query": "q"}"#.into()),
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
        ];
        for (req, want) in cases {
            let (status, body) = json_of(app.clone().oneshot(req).await.unwrap()).await;
            assert_eq!(status, want, "{body}");
            assert_eq!(body["success"], false);
            assert!(!body["error"].as_str().unwrap().is_empty());
        }
        // Under the limit, the same route answers.
        let small = serde_json::to_string(&json!({
            "user_id": "u", "messages": [{"content": "hello"}]
        }))
        .unwrap();
        let resp = app.oneshot(post("/aml/add", small)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
