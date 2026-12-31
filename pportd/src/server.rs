//! HTTP side: WebSocket clients on any path, and optionally the web UI files.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, FromRequest, Request, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use tokio::sync::broadcast::error::RecvError;
use tower::ServiceExt;
use tower_http::services::ServeDir;
use tracing::{debug, warn};

use crate::app::App;
use crate::protocol;

/// Biggest message accepted from a client. A full `setTimings` is far below.
const MAX_MESSAGE: usize = 256 * 1024;

#[derive(Clone)]
struct Shared {
    app: Arc<App>,
    web_root: Option<WebRoot>,
}

#[derive(Clone)]
struct WebRoot {
    dir: PathBuf,
    files: ServeDir,
}

/// Serve with `into_make_service_with_connect_info::<SocketAddr>()` to get
/// client addresses in the logs.
pub fn router(app: Arc<App>, web_root: Option<PathBuf>) -> Router {
    let web_root = web_root.map(|dir| WebRoot {
        files: ServeDir::new(&dir),
        dir,
    });
    Router::new()
        .fallback(entry)
        .with_state(Shared { app, web_root })
}

async fn entry(State(shared): State<Shared>, mut req: Request) -> Response {
    let who = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(a)| a.to_string())
        .unwrap_or_else(|| "client".into());

    let wants_ws = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));

    if wants_ws {
        return match WebSocketUpgrade::from_request(req, &()).await {
            Ok(ws) => ws
                .max_message_size(MAX_MESSAGE)
                .on_upgrade(move |socket| client(shared.app, socket, who)),
            Err(rejection) => rejection.into_response(),
        };
    }

    match shared.web_root {
        Some(root) => {
            if let Some(uri) = html_fallback(&root.dir, req.uri()) {
                *req.uri_mut() = uri;
            }
            root.files.oneshot(req).await.into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            "pportd: connect with a WebSocket (start with --web-root to serve the web UI)\n",
        )
            .into_response(),
    }
}

/// The pages link to `/settings?pin=2`: serve `settings.html` for that, like
/// the Vite dev server does. Only for extension-less paths whose `.html`
/// file exists.
fn html_fallback(root: &Path, uri: &Uri) -> Option<Uri> {
    let path = uri.path();
    let rel = path.trim_start_matches('/');
    if rel.is_empty()
        || path.ends_with('/')
        || rel.split('/').any(|s| s == ".." || s.contains('\\'))
        || Path::new(rel).extension().is_some()
        || !root.join(format!("{rel}.html")).is_file()
    {
        return None;
    }
    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{path}.html{query}").parse().ok()
}

async fn client(app: Arc<App>, mut socket: WebSocket, who: String) {
    debug!("{who} connected");
    let mut updates = app.subscribe();
    loop {
        let outgoing = tokio::select! {
            msg = socket.recv() => match msg {
                Some(Ok(Message::Text(text))) => app.handle_text(&text, &who),
                Some(Ok(Message::Binary(_))) => Some(
                    protocol::Response::Error {
                        id: None,
                        message: "binary messages are not supported, send JSON text".into(),
                    }
                    .to_json(),
                ),
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => None, // ping/pong are answered by axum
                Some(Err(e)) => {
                    debug!("{who}: {e}");
                    break;
                }
            },
            update = updates.recv() => match update {
                Ok(state) => {
                    if socket.send(Message::Text(state)).await.is_err() {
                        break;
                    }
                    None
                }
                // Too slow to keep up: skip to the current state.
                Err(RecvError::Lagged(n)) => {
                    warn!("{who} missed {n} updates");
                    Some(app.state_json(None))
                }
                Err(RecvError::Closed) => break,
            },
        };
        if let Some(text) = outgoing
            && socket.send(Message::Text(text.into())).await.is_err()
        {
            break;
        }
    }
    debug!("{who} disconnected");
}
