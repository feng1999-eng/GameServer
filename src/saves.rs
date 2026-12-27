//! Private save slots. Only the dedicated worker handles SQLite, even on retries.
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Path, Request, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use bytes::Bytes;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::Path as DbPath,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, mpsc, oneshot};

const MAX_BODY: usize = 256 * 1024;
const MAX_SLOTS: i64 = 1024; // 256 MiB of payload across the instance
const HISTORY: i64 = 8; // receipts per slot, never copies of old payloads
const CONCURRENCY: usize = 8;
const SAVE_BPS: f64 = 40_000.0;

struct Shared {
    games: HashSet<String>,
    auth_digest: Option<[u8; 32]>,
    pending: mpsc::Sender<Job>,
    readers: Semaphore,
}

struct Key {
    game: String,
    owner: [u8; 32],
    slot: u8,
}

struct Write {
    expected: i64,
    request_id: String,
    format: u32,
    data: Bytes,
}

enum Profile {
    Login,
    Rename(i64, String),
}

struct Job {
    profile: Option<Profile>,
    key: Key,
    write: Option<Write>,
    reply: oneshot::Sender<Result<Stored, Fault>>,
}

struct Stored {
    uid: Option<i64>,
    revision: i64,
    format: u32,
    data: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Unauthorized,
    Invalid,
    Missing,
    Conflict(i64),
    PayloadLimit,
    OutOfSpace,
    Busy,
    Storage,
}

impl From<rusqlite::Error> for Fault {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        use StatusCode as S;
        let (status, code) = match self {
            Self::Unauthorized => (S::UNAUTHORIZED, "AUTH"),
            Self::Invalid => (S::BAD_REQUEST, "BAD_REQUEST"),
            Self::Missing => (S::NOT_FOUND, "NOT_FOUND"),
            Self::Conflict(_) => (S::CONFLICT, "CONFLICT"),
            Self::PayloadLimit => (S::PAYLOAD_TOO_LARGE, "TOO_LARGE"),
            Self::OutOfSpace => (S::INSUFFICIENT_STORAGE, "CAPACITY"),
            Self::Busy => (S::TOO_MANY_REQUESTS, "BUSY"),
            Self::Storage => (S::SERVICE_UNAVAILABLE, "STORAGE"),
        };
        let mut out = (status, code).into_response();
        if let Self::Conflict(revision) = self {
            out.headers_mut().insert("x-revision", revision.into());
        }
        out.headers_mut()
            .insert("cache-control", "no-store".parse().unwrap());
        out
    }
}

impl IntoResponse for Stored {
    fn into_response(self) -> Response {
        let mut out = Body::from(self.data).into_response();
        let hdr = out.headers_mut();
        if let Some(uid) = self.uid {
            hdr.insert("x-player-id", uid.into());
        }
        hdr.insert("content-type", "application/octet-stream".parse().unwrap());
        hdr.insert("cache-control", "private, no-store".parse().unwrap());
        hdr.insert("x-revision", self.revision.into());
        hdr.insert("x-format-version", self.format.into());
        out
    }
}

pub fn router(
    path: &DbPath,
    access: String,
    games: Vec<String>,
) -> Result<Router, Box<dyn std::error::Error>> {
    let db = open_db(path)?;
    let (pending, mut queue) = mpsc::channel::<Job>(CONCURRENCY);
    std::thread::Builder::new()
        .name("save-writer".into())
        .spawn(move || {
            let mut db = db;
            let mut read_budget = Budget::new(SAVE_BPS, MAX_BODY);
            let mut write_budget = Budget::new(512_000.0, MAX_BODY);
            let mut requests = Budget::new(40.0, 40);
            while let Some(job) = queue.blocking_recv() {
                if job.reply.is_closed() {
                    continue;
                }
                let result = if !requests.allow(1) {
                    Err(Fault::Busy)
                } else if let Some(action) = job.profile {
                    player(&mut db, &job.key, action)
                } else if let Some(w) = job.write {
                    if write_budget.allow(w.data.len()) {
                        persist(&mut db, &job.key, w)
                    } else {
                        Err(Fault::Busy)
                    }
                } else {
                    load(&db, &job.key, &mut read_budget)
                };
                let _ = job.reply.send(result);
            }
        })?;
    let auth_digest = (!access.is_empty()).then(|| Sha256::digest(access.as_bytes()).into());
    let state = Arc::new(Shared {
        games: games.into_iter().collect(),
        auth_digest,
        pending,
        readers: Semaphore::new(CONCURRENCY),
    });
    Ok(Router::new()
        .route("/v1/saves/{game}/{slot}", get(handle).put(handle))
        .route(
            "/v1/players/{game}/me",
            axum::routing::post(profile).put(profile),
        )
        .with_state(state))
}

// Each direction can burst for one object. Charge before reading a blob from SQLite.
struct Budget {
    credit: f64,
    burst: f64,
    rate: f64,
    at: Instant,
}
impl Budget {
    fn new(rate: f64, burst: usize) -> Self {
        Self {
            credit: burst as f64,
            burst: burst as f64,
            rate,
            at: Instant::now(),
        }
    }
    fn allow(&mut self, n: usize) -> bool {
        let now = Instant::now();
        self.credit = (self.credit + self.rate * (now - self.at).as_secs_f64()).min(self.burst);
        self.at = now;
        if self.credit < n as f64 {
            return false;
        }
        self.credit -= n as f64;
        true
    }
}

fn single<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = headers.get_all(key).iter();
    let text = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(text)
}

fn hex_header<'a>(headers: &'a HeaderMap, key: &str, len: usize) -> Option<&'a str> {
    single(headers, key)
        .filter(|s| s.len() == len && s.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')))
}

async fn handle(
    State(app): State<Arc<Shared>>,
    Path((game, slot)): Path<(String, String)>,
    req: Request,
) -> Result<Stored, Fault> {
    let owner = authorize(&app, &game, &req)?;
    let headers = req.headers();
    if !matches!(slot.as_bytes(), [b'0'..=b'7']) {
        return Err(Fault::Invalid);
    }
    let key = Key {
        game,
        owner,
        slot: slot.as_bytes()[0] - b'0',
    };
    let _permit = app.readers.try_acquire().map_err(|_| Fault::Busy)?;
    let write = if req.method() == Method::PUT {
        let expected = single(headers, "x-expected-revision")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|v| *v >= 0)
            .ok_or(Fault::Invalid)?;
        let request_id = hex_header(headers, "x-request-id", 32)
            .ok_or(Fault::Invalid)?
            .to_owned();
        let format = if headers.contains_key("x-format-version") {
            single(headers, "x-format-version")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|v| *v > 0)
                .ok_or(Fault::Invalid)?
        } else {
            1
        };
        let data =
            tokio::time::timeout(Duration::from_secs(20), to_bytes(req.into_body(), MAX_BODY))
                .await
                .map_err(|_| Fault::Busy)?
                .map_err(|_| Fault::PayloadLimit)?;
        if data.is_empty() {
            return Err(Fault::Invalid);
        }
        Some(Write {
            expected,
            request_id,
            format,
            data,
        })
    } else {
        None
    };
    submit(&app, key, write, None).await
}

fn authorize(app: &Shared, game: &str, req: &Request) -> Result<[u8; 32], Fault> {
    let headers = req.headers();
    if let Some(expected) = app.auth_digest {
        let value = single(headers, "authorization")
            .and_then(|s| s.strip_prefix("Bearer "))
            .ok_or(Fault::Unauthorized)?;
        let supplied: [u8; 32] = Sha256::digest(value.as_bytes()).into();
        if expected != supplied {
            return Err(Fault::Unauthorized);
        }
    }
    let key = hex_header(headers, "x-save-key", 64).ok_or(Fault::Unauthorized)?;
    let owner = Sha256::digest(key.as_bytes()).into();
    if !app.games.contains(game) {
        return Err(Fault::Missing);
    }
    Ok(owner)
}

async fn profile(
    State(app): State<Arc<Shared>>,
    Path(game): Path<String>,
    req: Request,
) -> Result<Stored, Fault> {
    let owner = authorize(&app, &game, &req)?;
    let _permit = app.readers.try_acquire().map_err(|_| Fault::Busy)?;
    let login = req.method() == Method::POST;
    let rev = single(req.headers(), "x-expected-revision")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0);
    let raw = tokio::time::timeout(Duration::from_secs(5), to_bytes(req.into_body(), 48))
        .await
        .map_err(|_| Fault::Busy)?
        .map_err(|_| Fault::PayloadLimit)?;
    let action = if login {
        if !raw.is_empty() {
            return Err(Fault::Invalid);
        }
        Profile::Login
    } else {
        let name = std::str::from_utf8(&raw).map_err(|_| Fault::Invalid)?;
        if !(1..=12).contains(&name.chars().count())
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || ('一'..='鿿').contains(&c))
        {
            return Err(Fault::Invalid);
        }
        Profile::Rename(rev.ok_or(Fault::Invalid)?, name.to_owned())
    };
    submit(
        &app,
        Key {
            game,
            owner,
            slot: 0,
        },
        None,
        Some(action),
    )
    .await
}

fn player(db: &mut Connection, key: &Key, action: Profile) -> Result<Stored, Fault> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let prior = tx
        .query_row(
            "SELECT id,revision,name FROM players WHERE game=? AND owner=?",
            params![key.game, key.owner],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let (id, revision, name) = match (prior, action) {
        (None, Profile::Login) => {
            if tx.query_row("SELECT count(*) FROM players", [], |r| r.get::<_, i64>(0))? >= 1024 {
                return Err(Fault::OutOfSpace);
            }
            tx.execute(
                "INSERT INTO players(game,owner) VALUES(?,?)",
                params![key.game, key.owner],
            )?;
            let id = tx.last_insert_rowid();
            let name = format!("游客{id:06}");
            tx.execute("UPDATE players SET name=? WHERE id=?", params![name, id])?;
            (id, 1, name)
        }
        (Some(row), Profile::Login) => row,
        (None, _) => return Err(Fault::Missing),
        (Some((id, rev, _)), Profile::Rename(expected, name)) => {
            if rev != expected {
                return Err(Fault::Conflict(rev));
            }
            tx.execute(
                "UPDATE players SET name=?,revision=revision+1 WHERE id=?",
                params![name, id],
            )?;
            (id, rev + 1, name)
        }
    };
    tx.commit()?;
    Ok(Stored {
        uid: Some(id),
        revision,
        format: 1,
        data: name.into_bytes(),
    })
}

async fn submit(
    app: &Shared,
    key: Key,
    write: Option<Write>,
    profile: Option<Profile>,
) -> Result<Stored, Fault> {
    let (reply, rx) = oneshot::channel();
    app.pending
        .try_send(Job {
            profile,
            key,
            write,
            reply,
        })
        .map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => Fault::Busy,
            mpsc::error::TrySendError::Closed(_) => Fault::Storage,
        })?;
    tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .map_err(|_| Fault::Storage)?
        .map_err(|_| Fault::Storage)?
}

fn open_db(path: &DbPath) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = FULL;
        PRAGMA foreign_keys = ON;
        PRAGMA cache_size = -2048;
        PRAGMA wal_autocheckpoint = 256;
        PRAGMA journal_size_limit = 2097152;
        CREATE TABLE IF NOT EXISTS players (
          id INTEGER PRIMARY KEY AUTOINCREMENT, game TEXT NOT NULL, owner BLOB NOT NULL,
          name TEXT NOT NULL DEFAULT '', revision INTEGER NOT NULL DEFAULT 1, UNIQUE(game,owner));
        CREATE TABLE IF NOT EXISTS saves (
          game TEXT NOT NULL,
          owner BLOB NOT NULL,
          slot INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 7),
          revision INTEGER NOT NULL,
          format INTEGER NOT NULL,
          data BLOB NOT NULL CHECK (length(data) BETWEEN 1 AND 262144),
          updated INTEGER NOT NULL DEFAULT (unixepoch()),
          PRIMARY KEY (game,owner,slot)
        ) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS receipts (
          game TEXT NOT NULL,
          owner BLOB NOT NULL,
          slot INTEGER NOT NULL,
          request_id TEXT NOT NULL,
          revision INTEGER NOT NULL,
          format INTEGER NOT NULL,
          digest BLOB NOT NULL,
          PRIMARY KEY (game,owner,slot,request_id),
          FOREIGN KEY (game,owner,slot) REFERENCES saves(game,owner,slot) ON DELETE CASCADE
        ) WITHOUT ROWID;
    ",
    )?;
    Ok(db)
}

fn load(db: &Connection, key: &Key, budget: &mut Budget) -> Result<Stored, Fault> {
    let args = params![key.game, key.owner, key.slot];
    let len: u32 = db
        .query_row(
            "SELECT length(data) FROM saves WHERE game=?1 AND owner=?2 AND slot=?3",
            args,
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Fault::Missing)?;
    if !budget.allow(len as usize) {
        return Err(Fault::Busy);
    }
    Ok(db.query_row(
        "SELECT revision,format,data FROM saves WHERE game=?1 AND owner=?2 AND slot=?3",
        args,
        |r| {
            Ok(Stored {
                uid: None,
                revision: r.get(0)?,
                format: r.get(1)?,
                data: r.get(2)?,
            })
        },
    )?)
}

fn persist(db: &mut Connection, key: &Key, w: Write) -> Result<Stored, Fault> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let args = params![key.game, key.owner, key.slot];
    let current: i64 = tx
        .query_row(
            "SELECT revision FROM saves WHERE game=?1 AND owner=?2 AND slot=?3",
            args,
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let digest: [u8; 32] = Sha256::digest(&w.data).into();
    let prior: Option<(i64,u32,[u8;32])>=tx.query_row(
        "SELECT revision,format,digest FROM receipts WHERE game=?1 AND owner=?2 AND slot=?3 AND request_id=?4",
        params![key.game,key.owner,key.slot,w.request_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))
    ).optional()?;
    if let Some((revision, format, old_digest)) = prior {
        if w.expected != revision - 1 || w.format != format || old_digest != digest {
            return Err(Fault::Conflict(current));
        }
        return Ok(Stored {
            uid: None,
            revision,
            format,
            data: Vec::new(),
        });
    }
    if w.expected != current {
        return Err(Fault::Conflict(current));
    }
    if current == 0
        && tx.query_row("SELECT count(*) FROM saves", [], |r| r.get::<_, i64>(0))? >= MAX_SLOTS
    {
        return Err(Fault::OutOfSpace);
    }
    let revision = current.checked_add(1).ok_or(Fault::Storage)?;
    tx.execute(
        "INSERT INTO saves(game,owner,slot,revision,format,data) VALUES (?1,?2,?3,?4,?5,?6)
        ON CONFLICT(game,owner,slot) DO UPDATE SET revision=excluded.revision,
            format=excluded.format, data=excluded.data, updated=unixepoch()",
        params![
            key.game,
            key.owner,
            key.slot,
            revision,
            w.format,
            w.data.as_ref()
        ],
    )?;
    tx.execute(
        "INSERT INTO receipts(game,owner,slot,request_id,revision,format,digest)
        VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            key.game,
            key.owner,
            key.slot,
            w.request_id,
            revision,
            w.format,
            digest
        ],
    )?;
    tx.execute(
        "DELETE FROM receipts WHERE game=?1 AND owner=?2 AND slot=?3 AND revision<=?4",
        params![key.game, key.owner, key.slot, revision - HISTORY],
    )?;
    tx.commit()?;
    Ok(Stored {
        uid: None,
        revision,
        format: w.format,
        data: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        open_db(DbPath::new(":memory:")).unwrap()
    }
    fn key(game: &str, who: u8, slot: u8) -> Key {
        Key {
            game: game.to_owned(),
            owner: [who; 32],
            slot,
        }
    }
    fn write(expected: i64, id: u128, body: &'static [u8]) -> Write {
        Write {
            expected,
            request_id: format!("{id:032x}"),
            format: 2,
            data: Bytes::from_static(body),
        }
    }

    #[test]
    fn owner_game_and_slot_are_independent_namespaces() {
        let mut db = db();
        let mut budget = Budget::new(SAVE_BPS, MAX_BODY);
        let k = key("a", 1, 1);
        persist(&mut db, &k, write(0, 1, b"first")).unwrap();
        for other in [key("b", 1, 1), key("a", 2, 1), key("a", 1, 2)] {
            assert_eq!(load(&db, &other, &mut budget).err(), Some(Fault::Missing));
            persist(&mut db, &other, write(0, 1, b"second")).unwrap();
            assert_eq!(load(&db, &other, &mut budget).unwrap().data, b"second");
        }
        assert_eq!(load(&db, &k, &mut budget).unwrap().data, b"first");
    }

    #[test]
    fn retries_return_old_receipt_without_overwriting_newer_data() {
        let mut db = db();
        let k = key("a", 1, 1);
        for rev in 0..HISTORY {
            let saved = persist(&mut db, &k, write(rev, rev as u128, b"same")).unwrap();
            assert_eq!(saved.revision, rev + 1);
        }
        let replay = persist(&mut db, &k, write(0, 0, b"same")).unwrap();
        assert_eq!(replay.revision, 1);
        assert_eq!(
            persist(&mut db, &k, write(0, 0, b"different")).err(),
            Some(Fault::Conflict(HISTORY))
        );
        assert_eq!(
            persist(&mut db, &k, write(0, 99, b"stale")).err(),
            Some(Fault::Conflict(HISTORY))
        );
        persist(&mut db, &k, write(HISTORY, 99, b"last")).unwrap();
        assert_eq!(
            persist(&mut db, &k, write(0, 0, b"same")).err(),
            Some(Fault::Conflict(HISTORY + 1))
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM receipts", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            HISTORY
        );
        let saved = load(&db, &k, &mut Budget::new(SAVE_BPS, MAX_BODY)).unwrap();
        assert_eq!(saved.revision, HISTORY + 1);
        assert_eq!(saved.data, b"last");
    }

    #[test]
    fn failed_receipt_write_rolls_back_payload_and_revision() {
        let mut db = db();
        let k = key("a", 1, 1);
        persist(&mut db, &k, write(0, 1, b"saved")).unwrap();
        db.execute_batch("CREATE TRIGGER reject BEFORE INSERT ON receipts BEGIN SELECT RAISE(ABORT,'rejected'); END;").unwrap();
        assert_eq!(
            persist(&mut db, &k, write(1, 2, b"failed")).err(),
            Some(Fault::Storage)
        );
        let saved = load(&db, &k, &mut Budget::new(SAVE_BPS, MAX_BODY)).unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.data, b"saved");
    }

    #[test]
    fn capacity_blocks_new_slots_but_existing_slots_still_update() {
        let mut db = db();
        let k = key("a", 1, 1);
        persist(&mut db, &k, write(0, 1, b"saved")).unwrap();
        db.execute("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x < ?1)
            INSERT INTO saves(game,owner,slot,revision,format,data) SELECT 'b', x, 0, 1, 1, X'01' FROM n",
            [MAX_SLOTS-1]).unwrap();
        assert_eq!(
            persist(&mut db, &key("c", 1, 2), write(0, 1, b"x")).err(),
            Some(Fault::OutOfSpace)
        );
        assert_eq!(
            persist(&mut db, &k, write(1, 2, b"changed"))
                .unwrap()
                .revision,
            2
        );
        assert_eq!(
            load(&db, &k, &mut Budget::new(1.0, 2)).err(),
            Some(Fault::Busy)
        );
    }

    #[test]
    fn wal_and_receipts_survive_reopen() {
        let temp =
            std::env::temp_dir().join(format!("game-relay-test-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&temp).unwrap();
        let path = temp.join("test.sqlite");
        let k = key("a", 1, 0);
        {
            let mut disk = open_db(&path).unwrap();
            let mode: String = disk
                .pragma_query_value(None, "journal_mode", |r| r.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
            persist(&mut disk, &k, write(0, 1, b"saved")).unwrap();
        }
        {
            let mut disk = open_db(&path).unwrap();
            let receipt = persist(&mut disk, &k, write(0, 1, b"saved")).unwrap();
            assert_eq!(receipt.revision, 1);
            let saved = load(&disk, &k, &mut Budget::new(SAVE_BPS, MAX_BODY)).unwrap();
            assert_eq!(saved.data, b"saved");
        }
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(temp).unwrap();
    }

    async fn http(addr: std::net::SocketAddr, request: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        tokio::time::timeout(Duration::from_secs(3), stream.read_to_string(&mut response))
            .await
            .unwrap()
            .unwrap();
        response
    }

    #[tokio::test]
    async fn real_http_checks_auth_limits_and_compare_and_swap() {
        let router = router(DbPath::new(":memory:"), "test".into(), vec!["a".into()]).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let auth = format!(
            "Host: localhost\r\nConnection: close\r\nAuthorization: Bearer test\r\nX-Save-Key: {:064x}\r\n",
            42
        );
        let get = format!("GET /v1/saves/a/0 HTTP/1.1\r\n{auth}\r\n");
        for (req, code) in [
            (get.clone(), 404),
            (get.replace("Bearer test", "Bearer invalid"), 401),
            (get.replace("X-Save-Key: ", "X-Save-Key: A"), 401),
            (get.replace("/a/", "/b/"), 404),
            (get.replace("/a/0", "/a/8"), 400),
        ] {
            assert!(
                http(addr, &req)
                    .await
                    .starts_with(&format!("HTTP/1.1 {code}"))
            );
        }
        let put = |data: &str| {
            format!(
                "PUT /v1/saves/a/0 HTTP/1.1\r\n{auth}X-Expected-Revision: 0\r\nX-Request-ID: {:032x}\r\nContent-Length: {}\r\n\r\n{data}",
                1,
                data.len()
            )
        };
        let good = put("hello");
        for _ in 0..2 {
            let ack = http(addr, &good).await;
            assert!(ack.starts_with("HTTP/1.1 200"));
            assert!(ack.contains("x-revision: 1\r\n"));
        }
        let conflict = http(addr, &put("race")).await;
        assert!(conflict.starts_with("HTTP/1.1 409"));
        assert!(conflict.contains("x-revision: 1\r\n"));
        let bad = http(addr, &put("")).await;
        assert!(bad.starts_with("HTTP/1.1 400"));
        let huge = http(addr, &put(&"x".repeat(MAX_BODY + 1))).await;
        assert!(huge.starts_with("HTTP/1.1 413"));
        let read = http(addr, &get).await;
        assert!(read.starts_with("HTTP/1.1 200") && read.contains("x-format-version: 1\r\n"));
        assert!(read.ends_with("\r\n\r\nhello"));
        server.abort();
    }
}
