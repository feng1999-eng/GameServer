//! Local-only metrics. Scrapes read a cached body and never lock the Hub.
use axum::{
    Router,
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    routing::get,
};
use bytes::Bytes;
use std::{
    collections::HashMap,
    fmt::Write,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::net::TcpListener;

#[derive(Clone, Default)]
pub struct GameStats {
    pub rooms: usize,
    pub online: usize,
    pub bytes: u64,
    pub limited: u64,
    pub dropped: u64,
    pub resumes: u64,
}

#[derive(Default)]
pub struct Snapshot {
    pub games: HashMap<String, GameStats>,
    pub connections: usize,
    pub queue_max: usize,
    pub budget: u32,
}

#[derive(Default, Clone, Copy)]
struct Saves {
    requests: u64,
    failures: u64,
    seconds: f64,
}

#[derive(Default)]
pub struct Monitor {
    listener: Option<TcpListener>,
    saves: Arc<Mutex<Saves>>,
}

fn parse_port(value: &str) -> io::Result<u16> {
    value
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0 && value.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid GS_METRICS_PORT"))
}

impl Monitor {
    pub async fn bind() -> io::Result<Self> {
        let mut monitor = Self::default();
        if let Some(value) = std::env::var_os("GS_METRICS_PORT") {
            let port = parse_port(&value.to_string_lossy())?;
            monitor.listener =
                Some(TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?);
        }
        Ok(monitor)
    }

    pub fn track_saves(&self, db: Router) -> Router {
        if self.listener.is_none() {
            return db;
        }
        let saves = self.saves.clone();
        db.route_layer(middleware::from_fn(move |req: Request, next: Next| {
            let saves = saves.clone();
            async move {
                let start = Instant::now();
                let response = next.run(req).await;
                let mut stats = saves.lock().unwrap();
                stats.requests += 1;
                stats.failures += u64::from(response.status().is_server_error());
                stats.seconds += start.elapsed().as_secs_f64();
                response
            }
        }))
    }

    pub fn start(self, sample: impl Fn() -> Option<Snapshot> + Send + 'static) {
        let Some(listener) = self.listener else {
            return;
        };
        let cache = Arc::new(Mutex::new(None::<Bytes>));
        let reader = cache.clone();
        let app = Router::new().route(
            "/metrics",
            get(move || async move {
                let body = reader
                    .lock()
                    .unwrap()
                    .clone()
                    .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
                Ok::<_, StatusCode>((
                    [
                        ("content-type", "text/plain; version=0.0.4; charset=utf-8"),
                        ("cache-control", "no-store"),
                    ],
                    body,
                ))
            }),
        );
        tokio::spawn(async move {
            if axum::serve(listener, app).await.is_err() {
                eprintln!("metrics listener stopped");
            }
        });
        tokio::spawn(async move {
            let mut history = History::default();
            while let Some(snapshot) = sample() {
                let saves = *self.saves.lock().unwrap();
                let output = history.render(snapshot, saves, Instant::now(), resources());
                *cache.lock().unwrap() = Some(Bytes::from(output));
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn resources() -> Option<(f64, u64)> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage writes one rusage to the valid output pointer on success.
    let usage = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    let unit = if cfg!(target_os = "linux") { 1024 } else { 1 };
    Some((
        seconds(usage.ru_utime) + seconds(usage.ru_stime),
        usage.ru_maxrss as u64 * unit,
    ))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn resources() -> Option<(f64, u64)> {
    None
}

#[derive(Default)]
struct History {
    previous: Option<(Instant, u64, u64, u64)>,
    alarms: HashMap<&'static str, bool>,
}

impl History {
    fn alarm(&mut self, out: &mut String, name: &'static str, active: bool) {
        if self.alarms.insert(name, active).unwrap_or(false) != active {
            eprintln!("metrics {name} active={active}");
        }
        writeln!(out, "gs_alert_{name} {}", u8::from(active)).unwrap();
    }

    fn render(
        &mut self,
        s: Snapshot,
        saves: Saves,
        now: Instant,
        usage: Option<(f64, u64)>,
    ) -> String {
        let mut out = String::new();
        let mut bytes = 0;
        let mut drops = 0;
        let mut rooms = 0;
        for (game, g) in s.games {
            bytes += g.bytes;
            drops += g.dropped;
            rooms += g.rooms;
            for (name, value) in [
                ("rooms", g.rooms as u64),
                ("online", g.online as u64),
                ("relay_bytes_total", g.bytes),
                ("limited_total", g.limited),
                ("dropped_total", g.dropped),
                ("resumes_total", g.resumes),
            ] {
                writeln!(
                    out,
                    "gs_{name}{game_label} {value}",
                    game_label = format_args!("{{game=\"{game}\"}}")
                )
                .unwrap();
            }
        }
        let (at, old, failed, lost) = self
            .previous
            .replace((now, bytes, saves.failures, drops))
            .unwrap_or((now, 0, 0, 0));
        let rate = (bytes - old) as f64 / now.duration_since(at).as_secs_f64().max(0.001);
        writeln!(
            out,
            "gs_connections {}\ngs_queue_max {}\ngs_relay_bytes_per_second {rate:.3}",
            s.connections, s.queue_max
        )
        .unwrap();
        writeln!(
            out,
            "gs_save_requests_total {}\ngs_save_errors_total {}\ngs_save_seconds_total {:.6}",
            saves.requests, saves.failures, saves.seconds
        )
        .unwrap();
        if let Some((cpu, peak)) = usage {
            writeln!(
                out,
                "gs_cpu_seconds_total {cpu:.6}\ngs_peak_rss_bytes {peak}"
            )
            .unwrap();
            self.alarm(&mut out, "peak_memory", peak >= 192 * 1024 * 1024);
        }
        self.alarm(&mut out, "capacity", s.connections >= 103 || rooms >= 52);
        self.alarm(&mut out, "congestion", s.queue_max >= 12 || drops > lost);
        self.alarm(
            &mut out,
            "traffic",
            s.budget > 0 && rate >= f64::from(s.budget) * 0.8,
        );
        self.alarm(&mut out, "storage", saves.failures > failed);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ports() {
        for bad in ["", "0", "+1", " 1", "65536", "abc"] {
            assert!(parse_port(bad).is_err());
        }
        assert_eq!(parse_port("65535").unwrap(), 65535);
    }

    #[test]
    fn pressure_and_recovery() {
        let mut h = History::default();
        let now = Instant::now();
        let mut s = Snapshot {
            budget: 150_000,
            ..Default::default()
        };
        h.render(Snapshot::default(), Saves::default(), now, None);
        s.games.insert(
            "demo".into(),
            GameStats {
                bytes: 600_000,
                dropped: 1,
                ..Default::default()
            },
        );
        s.connections = 103;
        let saves = Saves {
            failures: 1,
            requests: 1,
            seconds: 0.2,
        };
        let body = h.render(
            s,
            saves,
            now + Duration::from_secs(5),
            Some((1., 201326592)),
        );
        for name in [
            "capacity",
            "traffic",
            "congestion",
            "storage",
            "peak_memory",
        ] {
            assert!(body.contains(&format!("gs_alert_{name} 1\n")));
        }
        let mut s = Snapshot {
            budget: 150_000,
            ..Default::default()
        };
        s.games.insert(
            "demo".into(),
            GameStats {
                bytes: 600_000,
                dropped: 1,
                ..Default::default()
            },
        );
        let body = h.render(s, saves, now + Duration::from_secs(10), None);
        assert!(
            body.lines()
                .filter(|l| l.starts_with("gs_alert_"))
                .all(|l| l.ends_with(" 0"))
        );
    }
}
