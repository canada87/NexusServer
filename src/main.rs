//! NexusServer: shares NexusMD's cloud notes between devices. Every note is a plain file in one
//! folder; its mtime is its version, and a write must name the version it was based on.

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path as UrlPath, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Serialize;
use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const VERSION: &str = "x-version";
const MAX_NOTE: usize = 8 * 1024 * 1024;

struct App {
    dir: PathBuf,
    token: String,
    /// Held while a write checks the version and replaces the file.
    lock: Mutex<()>,
}

#[derive(Serialize)]
struct Note {
    name: String,
    mtime: u64,
}

struct Error(StatusCode, String);
type Res<T> = Result<T, Error>;

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        eprintln!("{e}");
        Error(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// None when the note doesn't exist.
fn version(p: &Path) -> io::Result<Option<u64>> {
    match fs::metadata(p) {
        Ok(m) => Ok(Some(millis(m.modified()?))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl App {
    /// The file of a note. Names are plain file names, valid on Windows too; hidden ones are ours.
    fn path(&self, name: &str) -> Res<PathBuf> {
        let bad = name.is_empty()
            || name.len() > 200
            || name.starts_with(['.', ' '])
            || name.ends_with(['.', ' '])
            || name.contains(|c: char| c.is_control() || r#"/\<>:"|?*"#.contains(c));
        if bad {
            return Err(Error(StatusCode::BAD_REQUEST, format!("Invalid note name: {name}")));
        }
        Ok(self.dir.join(name))
    }

    fn list(&self) -> io::Result<Vec<Note>> {
        let mut out = Vec::new();
        for e in fs::read_dir(&self.dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !e.file_type()?.is_file() {
                continue;
            }
            // None: deleted since read_dir
            if let Some(mtime) = version(&e.path())? {
                out.push(Note { name, mtime });
            }
        }
        out.sort_by_key(|n| n.name.to_lowercase());
        Ok(out)
    }

    /// Replace a note based on version `base` (None: create it). Returns the new version.
    fn write(&self, name: &str, base: Option<u64>, data: &[u8]) -> Res<u64> {
        let p = self.path(name)?;
        let _guard = self.lock.lock().unwrap();
        // Names that differ only by case would be one note for clients on Windows.
        let taken = || -> io::Result<bool> {
            Ok(self.list()?.iter().any(|n| n.name.to_lowercase() == name.to_lowercase()))
        };
        if version(&p)? != base || (base.is_none() && taken()?) {
            return Err(Error(StatusCode::CONFLICT, "conflict".into()));
        }
        // Always newer than the version it replaces, even if the clock went back.
        let v = millis(SystemTime::now()).max(base.unwrap_or(0) + 1);
        let tmp = self.dir.join(".tmp");
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.set_modified(UNIX_EPOCH + Duration::from_millis(v))?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, &p)?;
        Ok(v)
    }
}

async fn list(State(app): State<Arc<App>>) -> Res<Json<Vec<Note>>> {
    Ok(Json(app.list()?))
}

async fn read(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Res<Response> {
    let p = app.path(&name)?;
    let _guard = app.lock.lock().unwrap(); // text and version must belong together
    match version(&p)? {
        Some(v) => Ok(([(VERSION, v.to_string())], fs::read(&p)?).into_response()),
        None => Err(Error(StatusCode::NOT_FOUND, "Note not found".into())),
    }
}

async fn write(
    State(app): State<Arc<App>>,
    UrlPath(name): UrlPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Res<Response> {
    let base = match headers.get(VERSION) {
        None => None,
        Some(v) => Some(
            v.to_str()
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| Error(StatusCode::BAD_REQUEST, format!("Invalid {VERSION} header")))?,
        ),
    };
    let v = app.write(&name, base, &body)?;
    Ok(([(VERSION, v.to_string())], StatusCode::NO_CONTENT).into_response())
}

async fn delete(State(app): State<Arc<App>>, UrlPath(name): UrlPath<String>) -> Res<StatusCode> {
    let p = app.path(&name)?;
    let _guard = app.lock.lock().unwrap();
    match fs::remove_file(p) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

async fn auth(State(app): State<Arc<App>>, req: Request, next: Next) -> Response {
    let given = req
        .headers()
        .get("authorization")
        .and_then(|v| v.as_bytes().strip_prefix(b"Bearer "))
        .unwrap_or_default();
    let want = app.token.as_bytes();
    // Constant time: the comparison doesn't stop at the first wrong byte.
    let diff = given.iter().zip(want).fold(given.len() ^ want.len(), |d, (a, b)| d | (a ^ b) as usize);
    if diff != 0 {
        return (StatusCode::UNAUTHORIZED, "Wrong token").into_response();
    }
    next.run(req).await
}

fn router(dir: PathBuf, token: String) -> Router {
    let app = Arc::new(App { dir, token, lock: Mutex::new(()) });
    Router::new()
        .route("/notes", get(list))
        .route("/notes/{name}", get(read).put(write).delete(delete))
        .layer(DefaultBodyLimit::max(MAX_NOTE))
        .layer(middleware::from_fn_with_state(app.clone(), auth))
        .with_state(app)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let env = |k: &str, default: &str| std::env::var(k).unwrap_or_else(|_| default.into());
    let token = env("NEXUS_TOKEN", "");
    if token.len() < 16 {
        eprintln!("Set NEXUS_TOKEN to a secret of at least 16 characters");
        std::process::exit(1);
    }
    let dir = PathBuf::from(env("NEXUS_DATA_DIR", "data"));
    fs::create_dir_all(&dir)?;
    let listener = tokio::net::TcpListener::bind(env("NEXUS_LISTEN", "0.0.0.0:8080")).await?;
    println!("NexusServer on {}, notes in {}", listener.local_addr()?, dir.display());
    axum::serve(listener, router(dir, token)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use tower::ServiceExt;

    const TOKEN: &str = "test-token-0123456789";

    fn setup(name: &str) -> Router {
        let dir = std::env::temp_dir().join(format!("nexusserver-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        router(dir, TOKEN.into())
    }

    /// Returns status, version header and body.
    async fn call(app: &Router, method: &str, uri: &str, base: Option<u64>, body: &str) -> (u16, Option<u64>, String) {
        let mut req = Request::builder().method(method).uri(uri).header("authorization", format!("Bearer {TOKEN}"));
        if let Some(v) = base {
            req = req.header(VERSION, v.to_string());
        }
        let res = app.clone().oneshot(req.body(Body::from(body.to_owned())).unwrap()).await.unwrap();
        let v = res.headers().get(VERSION).map(|v| v.to_str().unwrap().parse().unwrap());
        let status = res.status().as_u16();
        let text = to_bytes(res.into_body(), MAX_NOTE).await.unwrap();
        (status, v, String::from_utf8(text.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn stale_writes_never_overwrite() {
        let app = setup("versions");
        let (s, v1, _) = call(&app, "PUT", "/notes/caff%C3%A8%20a.md", None, "one").await;
        assert_eq!(s, 204);
        assert_eq!(call(&app, "PUT", "/notes/caff%C3%A8%20a.md", None, "again").await.0, 409);
        assert_eq!(call(&app, "PUT", "/notes/CAFF%C3%88%20A.md", None, "again").await.0, 409);
        let (s, v2, _) = call(&app, "PUT", "/notes/caff%C3%A8%20a.md", v1, "two").await;
        assert_eq!(s, 204);
        assert!(v2 > v1);
        assert_eq!(call(&app, "PUT", "/notes/caff%C3%A8%20a.md", v1, "stale").await.0, 409);
        assert_eq!(call(&app, "GET", "/notes/caff%C3%A8%20a.md", None, "").await, (200, v2, "two".into()));

        let (_, _, list) = call(&app, "GET", "/notes", None, "").await;
        let list: serde_json::Value = serde_json::from_str(&list).unwrap();
        assert_eq!(list, serde_json::json!([{ "name": "caffè a.md", "mtime": v2 }]));

        assert_eq!(call(&app, "DELETE", "/notes/caff%C3%A8%20a.md", None, "").await.0, 204);
        assert_eq!(call(&app, "GET", "/notes/caff%C3%A8%20a.md", None, "").await.0, 404);
        assert_eq!(call(&app, "PUT", "/notes/caff%C3%A8%20a.md", v2, "ghost").await.0, 409);
    }

    #[tokio::test]
    async fn names_cannot_leave_the_folder() {
        let app = setup("names");
        for n in ["..%2Fx.md", "..", "a%5Cb.md", ".tmp", "C%3Ax.md", "a%00.md", "x."] {
            assert_eq!(call(&app, "PUT", &format!("/notes/{n}"), None, "x").await.0, 400, "{n}");
        }
    }

    #[tokio::test]
    async fn every_route_needs_the_token() {
        let app = setup("auth");
        for (method, uri) in [("GET", "/notes"), ("GET", "/notes/a.md"), ("PUT", "/notes/a.md"), ("DELETE", "/notes/a.md")] {
            for token in ["", "Bearer ", "Bearer test-token-012345678x", "Bearer test-token-01234567890"] {
                let req = Request::builder().method(method).uri(uri).header("authorization", token);
                let res = app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
                assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
            }
        }
    }
}
