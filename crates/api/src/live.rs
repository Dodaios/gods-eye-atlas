//! Server-sent events: the journal as it is written, and the progress of an answer.

use crate::Ctx;
use atlas_core::domain::Activity;
use atlas_core::models::CancellationToken;
use atlas_core::{ActivityFilter, Ask, Permission, Result, Viewer};
use axum::body::{Body, Bytes};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use std::convert::Infallible;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

/// Keeps proxies and browsers from closing a quiet connection.
const HEARTBEAT: Duration = Duration::from_secs(20);

fn event(name: &str, id: Option<i64>, data: &impl Serialize) -> Bytes {
    let id = id.map(|i| format!("id: {i}\n")).unwrap_or_default();
    // Serialised JSON has no line breaks, so one data line is enough.
    format!("event: {name}\n{id}data: {}\n\n", serde_json::to_string(data).unwrap_or_default()).into()
}

fn sse(stream: impl Stream<Item = Bytes> + Send + 'static) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/event-stream"),
        (header::CACHE_CONTROL, "no-store"),
        (header::HeaderName::from_static("x-accel-buffering"), "no"),
    ];
    (headers, Body::from_stream(stream.map(Ok::<_, Infallible>))).into_response()
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Since {
    /// Continue after this entry; at most the 500 newest are repeated.
    after_id: Option<i64>,
}

/// Entries as they are written. `gap` tells a slow reader to load the list again.
pub(crate) async fn activity(ctx: Ctx, since: Since) -> Result<Response> {
    let mut live = ctx.atlas.subscribe();
    let viewer = ctx.viewer();
    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let missed: Vec<Activity> = match since.after_id {
        Some(after) => {
            let v = viewer.clone();
            let mut m = ctx.atlas.blocking(move |a| a.activity(&v, &ActivityFilter { limit: Some(500), ..Default::default() })).await?;
            m.retain(|a| a.id > after);
            m.reverse();
            m
        }
        None => vec![],
    };
    tokio::spawn(async move {
        let send = |b: Bytes| tx.send(b);
        if send("retry: 3000\n\n".into()).await.is_err() {
            return;
        }
        let mut last = 0;
        for a in missed {
            last = a.id;
            if send(event("activity", Some(a.id), &a)).await.is_err() {
                return;
            }
        }
        loop {
            let next = tokio::select! {
                n = live.recv() => Some(n),
                () = tokio::time::sleep(HEARTBEAT) => None,
                () = tx.closed() => return,
            };
            // Whoever signed out or lost the key in the meantime hears nothing more.
            let viewer = match crate::guard::identify(&ctx.server, &ctx.headers).await {
                Ok(Some(c)) if c.may(Permission::Read) => c.viewer(),
                _ => return,
            };
            let Some(next) = next else {
                if send(": still here\n\n".into()).await.is_err() {
                    return;
                }
                continue;
            };
            let chunk = match next {
                Ok(a) if a.id > last && ctx.atlas.may_see_activity(&viewer, &a) => event("activity", Some(a.id), &a),
                Ok(_) => continue,
                Err(RecvError::Lagged(n)) => event("gap", None, &n),
                Err(RecvError::Closed) => return,
            };
            if send(chunk).await.is_err() {
                return;
            }
        }
    });
    Ok(sse(ReceiverStream::new(rx)))
}

/// Progress of an answer (`progress`), then the answer with its evidence (`answer`) or the reason
/// why there is none (`problem`). Closing the connection stops the model.
pub(crate) async fn ask(ctx: Ctx, question: Ask) -> Result<Response> {
    let (viewer, owner): (Viewer, String) = (ctx.viewer(), ctx.actor());
    let (tx, rx) = mpsc::channel::<Bytes>(256);
    tokio::spawn(async move {
        let cancel = CancellationToken::new();
        let work = async {
            let progress = tx.clone();
            // A reader that cannot keep up loses progress text, never the answer.
            let mut report = move |e| drop(progress.try_send(event("progress", None, &e)));
            ctx.atlas.ask(&viewer, &owner, question, &cancel, &mut report).await
        };
        tokio::pin!(work);
        let result = loop {
            tokio::select! {
                r = &mut work => break r,
                () = tx.closed() => cancel.cancel(),
                () = tokio::time::sleep(HEARTBEAT) => drop(tx.try_send(": still here\n\n".into())),
            }
            if cancel.is_cancelled() {
                break work.await;
            }
        };
        let last = match result {
            Ok(a) => event("answer", None, &a),
            Err(e) => event("problem", None, &serde_json::json!({"detail": e.to_string()})),
        };
        let _ = tx.send(last).await;
    });
    Ok(sse(ReceiverStream::new(rx)))
}
