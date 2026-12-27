use crate::{rooms::Hub, wire::Hello};
use axum::{
    Router,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use bytes::Bytes;
use prost::Message as _;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{Semaphore, mpsc},
    time::{Instant, timeout},
};

const MAX_CONNECTIONS: usize = 128;
struct Server {
    hub: Mutex<Hub>,
    access: String,
    pool: Arc<Semaphore>,
}

pub fn router(
    games: HashMap<String, usize>,
    access: String,
    monitor: crate::metrics::Monitor,
) -> Router {
    let server = Arc::new(Server {
        hub: Mutex::new(Hub::new(games)),
        access,
        pool: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
    });
    let source = Arc::downgrade(&server);
    monitor.start(move || {
        let s = source.upgrade()?;
        let mut snapshot = s.hub.lock().unwrap().snapshot();
        snapshot.connections = MAX_CONNECTIONS - s.pool.available_permits();
        Some(snapshot)
    });
    let guard = Arc::downgrade(&server);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(s) = guard.upgrade() else { break };
            s.hub.lock().unwrap().sweep();
        }
    });
    Router::new()
        .route("/healthz", get(|| async { "ok\n" }))
        .route("/ws", get(upgrade))
        .with_state(server)
}
async fn upgrade(State(s): State<Arc<Server>>, ws: WebSocketUpgrade) -> Response {
    let Ok(permit) = s.pool.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    ws.max_message_size(16384)
        .max_frame_size(16384)
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(65536)
        .on_upgrade(move |mut socket| async move {
            let _permit = permit;
            if let Err(reason) = session(&mut socket, s).await {
                let _ = send(
                    &mut socket,
                    Message::Binary(Bytes::from(format!("\x7f{reason}"))),
                )
                .await;
            }
            let _ = send(&mut socket, Message::Close(None)).await;
        })
}
async fn send(ws: &mut WebSocket, msg: Message) -> bool {
    matches!(
        timeout(Duration::from_secs(4), ws.send(msg)).await,
        Ok(Ok(()))
    )
}
async fn session(ws: &mut WebSocket, s: Arc<Server>) -> Result<(), &'static str> {
    let Ok(Some(Ok(Message::Binary(data)))) = timeout(Duration::from_secs(6), ws.recv()).await
    else {
        return Err("HELLO");
    };
    if data.len() > 512 || data.first() != Some(&0) {
        return Err("HELLO");
    }
    let hello = Hello::decode(&data[1..]).map_err(|_| "PROTO")?;
    if hello.access != s.access {
        return Err("ACCESS");
    }
    let (tx, mut rx) = mpsc::channel(16);
    let id = s.hub.lock().unwrap().join(hello, tx)?;
    let mut ping = tokio::time::interval(Duration::from_secs(8));
    ping.tick().await;
    let mut last = Instant::now();
    let mut explicit = false;
    let result = loop {
        tokio::select! {
            frame = rx.recv() => {
                let Some(packet) = frame else { break Ok(()) };
                if !send(ws, Message::Binary(packet)).await { break Ok(()) }
            }
            _ = ping.tick() => {
                if last.elapsed() > Duration::from_secs(24)
                    || !send(ws, Message::Ping(Bytes::new())).await
                    || !send(ws, Message::Binary(Bytes::from_static(&[125]))).await {
                    break Ok(())
                }
            }
            msg = ws.recv() => {
                last = Instant::now();
                match msg {
                    Some(Ok(Message::Binary(data))) if data.as_ref() == [126] => {
                        explicit = true;
                        break Ok(())
                    }
                    Some(Ok(Message::Binary(data))) => {
                        if let Err(err) = s.hub.lock().unwrap().relay(id, data) {
                            break Err(err)
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) => {
                        let _ = timeout(Duration::from_secs(2), futures_util::SinkExt::flush(ws)).await;
                        break Ok(())
                    }
                    Some(Ok(Message::Text(_))) => break Err("BINARY"),
                    _ => break Ok(()),
                }
            }
        }
    };
    s.hub.lock().unwrap().leave(id, explicit);
    result
}
