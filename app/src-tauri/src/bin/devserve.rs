//! The backend over local HTTP, so the real interface can be tested in a browser. An agent can be
//! told to run commands through it, so it listens on this machine only and wants a token.
//! SLAVE_TOKEN, SLAVE_DATA (its data folder), SLAVE_PORT.

use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{self, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::Value;
use slave_core::api;
use slave_core::runtime::{Runtime, Timing};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

#[derive(Clone)]
struct Server {
    runtime: Arc<Runtime>,
    notices: broadcast::Sender<String>,
    token: Arc<str>,
}

#[derive(Deserialize)]
struct Token {
    token: String,
}

async fn call(
    State(server): State<Server>,
    Path(name): Path<String>,
    headers: HeaderMap,
    Json(args): Json<Value>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if headers.get("x-token").and_then(|t| t.to_str().ok()) != Some(&*server.token) {
        return Err((StatusCode::UNAUTHORIZED, "token".into()));
    }
    let answer = api::call(&server.runtime, &name, args).await;
    answer.map(Json).map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn notices(
    State(server): State<Server>,
    Query(asked): Query<Token>,
) -> Result<Sse<impl Stream<Item = Result<sse::Event, Infallible>>>, StatusCode> {
    if asked.token != *server.token {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let notices = BroadcastStream::new(server.notices.subscribe());
    // a proxy in between opens the stream only once something came through it
    let opening = tokio_stream::once(Ok(sse::Event::default().comment("open")));
    let notices = notices.filter_map(|n| n.ok().map(|n| Ok(sse::Event::default().data(n))));
    Ok(Sse::new(opening.chain(notices)))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    slave_core::run_if_asked();
    serve()
}

#[tokio::main]
async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("SLAVE_TOKEN")?;
    let data = PathBuf::from(std::env::var("SLAVE_DATA")?);
    let port: u16 = std::env::var("SLAVE_PORT").unwrap_or_else(|_| "5191".into()).parse()?;
    let (sender, _) = broadcast::channel(10_000);
    let notices_out = sender.clone();
    let sink = Box::new(move |notice| {
        if let Ok(text) = serde_json::to_string(&notice) {
            let _ = notices_out.send(text);
        }
    });
    let runtime = Runtime::new(&data, Timing::default(), sink)?;
    tokio::spawn(Runtime::keep_time(Arc::downgrade(&runtime)));
    runtime.serve_pages(Box::new(|path| {
        let kind = match path.rsplit('.').next()? {
            "html" => "text/html",
            "js" => "text/javascript",
            "css" => "text/css",
            "png" => "image/png",
            _ => "application/json",
        };
        Some((std::fs::read(format!("../dist/{path}")).ok()?, kind.into()))
    }));
    tokio::spawn(Runtime::open_phone(runtime.clone()));
    let router = Router::new()
        .route("/api/call/:name", post(call))
        .route("/api/notices", get(notices))
        // minutes of sound, many pictures
        .layer(DefaultBodyLimit::max(32 << 20))
        .with_state(Server { runtime, notices: sender, token: token.into() });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    axum::serve(listener, router).await?;
    Ok(())
}
