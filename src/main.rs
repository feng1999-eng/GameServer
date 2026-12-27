mod gateway;
mod metrics;
mod rooms;
mod saves;
mod wire;

use std::{collections::HashMap, env};
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    games: HashMap<String, usize>,
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = env::var("GS_CONFIG").unwrap_or_else(|_| "config/games.toml".into());
    let cfg: Config = toml::from_str(&std::fs::read_to_string(file)?)?;
    if cfg.games.is_empty()
        || cfg.games.iter().any(|(name, seats)| {
            name.is_empty()
                || name.len() > 32
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || !(2..=4).contains(seats)
        })
    {
        return Err("invalid game registry".into());
    }
    let access = env::var("GS_ACCESS").unwrap_or_default();
    if (access.is_empty() && env::var_os("GS_PRIVATE").is_some())
        || (!access.is_empty() && !(32..=96).contains(&access.len()))
    {
        return Err("invalid GS_ACCESS".into());
    }
    let addr = std::net::SocketAddr::from((
        [127, 0, 0, 1],
        env::var("GS_PORT")
            .unwrap_or_else(|_| "17890".into())
            .parse()?,
    ));
    let socket = tokio::net::TcpListener::bind(addr).await?;
    let monitor = metrics::Monitor::bind().await?;
    let path = env::var("GS_DB").unwrap_or_else(|_| "saves.db".into());
    let db = saves::router(
        std::path::Path::new(&path),
        access.clone(),
        cfg.games.keys().cloned().collect(),
    )?;
    let db = monitor.track_saves(db);
    let app = gateway::router(cfg.games, access, monitor).merge(db);
    eprintln!(
        "game-relay {} listening on {}",
        env!("CARGO_PKG_VERSION"),
        addr
    );
    axum::serve(socket, app).await?;
    Ok(())
}
