//! All Hub operations are synchronous. No lock is held over socket I/O.
use crate::metrics::{GameStats, Snapshot};
use crate::wire::{self, Hello, Welcome};
use bytes::Bytes;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::Sender;

const GRACE: Duration = Duration::from_secs(60);
const MAX_ROOMS: usize = 64;
const ROOM_BPS: u32 = 60_000;
const GLOBAL_BPS: u32 = 150_000;
type Outbox = Sender<Bytes>;
type Links = HashMap<u64, (u32, usize)>;
type Failure = &'static str;

/// One second of burst credit; use the monotonic clock even across an idle period.
struct Budget {
    at: Instant,
    rate: f64,
    credit: f64,
}

impl Budget {
    fn new(at: Instant, rate: u32) -> Self {
        Self {
            at,
            rate: rate.into(),
            credit: rate.into(),
        }
    }

    fn take(&mut self, now: Instant, cost: u32) -> bool {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        self.credit = (self.credit + elapsed * self.rate).min(self.rate);
        self.at = now;
        if self.credit < f64::from(cost) {
            return false;
        }
        self.credit -= f64::from(cost);
        true
    }
}

struct Link {
    id: u64,
    tx: Outbox,
}

struct Player {
    resume: String,
    link: Option<Link>,
    expires: Instant,
    packets: Budget,
}

impl Player {
    fn detach(&mut self, links: &mut Links, now: Instant) {
        if let Some(old) = self.link.take() {
            links.remove(&old.id);
            self.expires = now + GRACE;
        }
    }

    fn expired(&self, now: Instant) -> bool {
        self.link.is_none() && self.expires <= now
    }

    /// A full queue means a resync is required. Never block another player.
    fn deliver(&mut self, links: &mut Links, now: Instant, bytes: Bytes) -> bool {
        if let Some(link) = &self.link
            && link.tx.try_send(bytes).is_err()
        {
            self.detach(links, now);
            return false;
        }
        true
    }
}

struct Room {
    game: String,
    epoch: u32,
    seats: Vec<Option<Player>>,
    traffic: Budget,
}

impl Room {
    fn online(&self) -> u32 {
        let mut mask = 0;
        for (i, seat) in self.seats.iter().enumerate() {
            if seat.as_ref().is_some_and(|p| p.link.is_some()) {
                mask |= 1 << i;
            }
        }
        mask
    }

    fn announce(&mut self, code: u32, links: &mut Links, now: Instant) {
        let mut reserved_mask = 0;
        for (i, slot) in self.seats.iter().enumerate() {
            if slot.is_some() {
                reserved_mask |= 1 << i;
            }
        }
        // Retry only when a peer just detached. Each retry strictly reduces membership.
        loop {
            let mask = self.online();
            let mut stable = true;
            for (seat, member) in self.seats.iter_mut().enumerate() {
                if let Some(p) = member
                    && p.link.is_some()
                {
                    let packet = Welcome {
                        code: code.to_string(),
                        seat: seat as u32,
                        epoch: self.epoch,
                        resume: p.resume.clone(),
                        mask,
                        reserved_mask,
                    };
                    stable &= p.deliver(links, now, packet.frame());
                }
            }
            if stable {
                break;
            }
        }
    }

    fn close(&mut self, links: &mut Links) {
        for p in self.seats.iter_mut().flatten() {
            if let Some(link) = p.link.take() {
                links.remove(&link.id);
                let _ = link.tx.try_send(Bytes::from_static(b"\x7fROOM_CLOSED"));
            }
        }
    }
}

pub struct Hub {
    games: HashMap<String, usize>,
    rooms: HashMap<u32, Room>,
    links: Links,
    serial: u64,
    stats: HashMap<String, GameStats>,
    traffic: Budget,
    admissions: Budget,
}

impl Hub {
    pub fn new(games: HashMap<String, usize>) -> Self {
        let now = Instant::now();
        Self {
            stats: games
                .keys()
                .map(|id| (id.clone(), GameStats::default()))
                .collect(),
            games,
            rooms: HashMap::new(),
            links: HashMap::new(),
            serial: 0,
            traffic: Budget::new(now, GLOBAL_BPS),
            admissions: Budget::new(now, 32),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut out = Snapshot {
            games: self.stats.clone(),
            budget: GLOBAL_BPS,
            ..Default::default()
        };
        for room in self.rooms.values() {
            let stats = out.games.get_mut(&room.game).expect("registered game");
            stats.rooms += 1;
            for link in room.seats.iter().flatten().filter_map(|p| p.link.as_ref()) {
                stats.online += 1;
                out.queue_max = out
                    .queue_max
                    .max(link.tx.max_capacity() - link.tx.capacity());
            }
        }
        out
    }

    pub fn join(&mut self, hello: Hello, tx: Outbox) -> Result<u64, Failure> {
        let now = Instant::now();
        if !self.admissions.take(now, 1) {
            return Err("BUSY");
        }
        if hello.version != 1 {
            return Err("VERSION");
        }
        let capacity = *self
            .games
            .get(&hello.game)
            .filter(|&&n| (2..=4).contains(&n))
            .ok_or("GAME")?;
        if tx.is_closed() || tx.capacity() == 0 {
            return Err("CLOSED");
        }
        self.sweep_at(now);
        let code;
        let seat;
        if hello.code.is_empty() {
            if !hello.resume.is_empty() {
                return Err("BAD_CODE");
            }
            if self.rooms.len() >= MAX_ROOMS {
                return Err("BUSY");
            }
            code = (0..16)
                .map(|_| rand::random_range(100_000..=999_999))
                .find(|c| !self.rooms.contains_key(c))
                .ok_or("BUSY")?;
            self.rooms.insert(
                code,
                Room {
                    game: hello.game,
                    epoch: rand::random_range(1..=u32::MAX),
                    seats: (0..capacity).map(|_| None).collect(),
                    traffic: Budget::new(now, ROOM_BPS),
                },
            );
            seat = 0;
        } else {
            if hello.code.len() != 6 || !hello.code.bytes().all(|b| b.is_ascii_digit()) {
                return Err("BAD_CODE");
            }
            code = hello.code.parse().map_err(|_| "BAD_CODE")?;
            let room = self
                .rooms
                .get(&code)
                .filter(|r| r.game == hello.game)
                .ok_or("NO_ROOM")?;
            if hello.resume.is_empty() {
                if room.online() & 1 == 0 {
                    return Err("HOST_AWAY");
                }
                seat = room.seats.iter().position(Option::is_none).ok_or("FULL")?;
            } else {
                seat = room
                    .seats
                    .iter()
                    .position(|s| s.as_ref().is_some_and(|p| p.resume == hello.resume))
                    .ok_or("BAD_RESUME")?;
            }
        }
        let room = self.rooms.get_mut(&code).expect("room validated above");
        let member = room.seats[seat].get_or_insert_with(|| Player {
            resume: format!("{:032x}", rand::random::<u128>()),
            link: None,
            expires: now,
            packets: Budget::new(now, 60),
        });
        member.detach(&mut self.links, now);
        self.serial += 1;
        let id = self.serial;
        self.links.insert(id, (code, seat));
        member.link = Some(Link { id, tx });
        room.announce(code, &mut self.links, now);
        if self.links.contains_key(&id) {
            if !hello.resume.is_empty() {
                self.stats
                    .get_mut(&room.game)
                    .expect("registered game")
                    .resumes += 1;
            }
            Ok(id)
        } else {
            Err("CLOSED")
        }
    }

    pub fn relay(&mut self, id: u64, frame: Bytes) -> Result<(), Failure> {
        let &(code, seat) = self.links.get(&id).ok_or("CLOSED")?;
        let room = self.rooms.get_mut(&code).ok_or("NO_ROOM")?;
        let mask = wire::recipients(&frame, seat, room.epoch, room.seats.len())?;
        let now = Instant::now();
        let source = room.seats[seat].as_mut().ok_or("CLOSED")?;
        let stats = self.stats.get_mut(&room.game).expect("registered game");
        if !source.packets.take(now, 1) {
            stats.limited += 1;
            return Err("RATE");
        }
        let dests = room.online() & mask;
        // Inputs in flight at the time of a disconnect have no recipient.
        let cost = frame.len() as u32 * dests.count_ones();
        if cost == 0 {
            return Ok(());
        }
        if !room.traffic.take(now, cost) || !self.traffic.take(now, cost) {
            stats.limited += 1;
            return Err("BANDWIDTH");
        }
        let mut changed = false;
        for (i, s) in room.seats.iter_mut().enumerate() {
            if dests & (1 << i) != 0
                && let Some(p) = s
            {
                if p.deliver(&mut self.links, now, frame.clone()) {
                    stats.bytes += frame.len() as u64;
                } else {
                    stats.dropped += 1;
                    changed = true;
                }
            }
        }
        if changed {
            room.announce(code, &mut self.links, now);
        }
        Ok(())
    }

    pub fn leave(&mut self, id: u64, explicit: bool) {
        let Some((code, seat)) = self.links.remove(&id) else {
            return; // The connection may already have been replaced by resume.
        };
        let Some(room) = self.rooms.get_mut(&code) else {
            return;
        };
        let now = Instant::now();
        if explicit {
            room.seats[seat] = None;
            if seat == 0 {
                room.close(&mut self.links);
                self.rooms.remove(&code);
                return;
            }
        } else if let Some(p) = &mut room.seats[seat] {
            p.detach(&mut self.links, now);
        }
        room.announce(code, &mut self.links, now);
    }

    pub fn sweep(&mut self) {
        self.sweep_at(Instant::now());
    }

    fn sweep_at(&mut self, now: Instant) {
        let links = &mut self.links;
        self.rooms.retain(|&code, room| {
            // A cancelled gateway task can drop the receiver without calling leave.
            let mut changed = false;
            for p in room.seats.iter_mut().flatten() {
                if p.link.as_ref().is_some_and(|link| link.tx.is_closed()) {
                    p.detach(links, now);
                    changed = true;
                }
            }
            if room.seats[0].as_ref().is_none_or(|host| host.expired(now)) {
                room.close(links);
                return false;
            }
            for s in room.seats.iter_mut().skip(1) {
                if s.as_ref().is_some_and(|p| p.expired(now)) {
                    *s = None;
                    changed = true;
                }
            }
            if changed {
                room.announce(code, links, now);
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;
    use tokio::sync::mpsc::{self, Receiver};

    fn hub() -> Hub {
        Hub::new([("a".to_string(), 4), ("b".to_string(), 2)].into())
    }

    fn hello(game: &str, code: &str, resume: &str) -> Hello {
        Hello {
            game: game.into(),
            version: 1,
            code: code.into(),
            resume: resume.into(),
            access: String::new(),
        }
    }

    fn welcome(rx: &mut Receiver<Bytes>) -> Welcome {
        let msg = rx.try_recv().unwrap();
        assert_eq!(msg[0], 0);
        Welcome::decode(&msg[1..]).unwrap()
    }

    fn connect(h: &mut Hub, req: Hello) -> (u64, Welcome, Receiver<Bytes>) {
        let (tx, mut rx) = mpsc::channel(4);
        let id = h.join(req, tx).unwrap();
        (id, welcome(&mut rx), rx)
    }

    fn denied(h: &mut Hub, req: Hello, expected: &'static str) {
        let (tx, _rx) = mpsc::channel(4);
        assert_eq!(h.join(req, tx), Err(expected));
    }

    fn packet(epoch: u32, from: u8, to: u8, len: usize) -> Bytes {
        let mut v = vec![0; len];
        v[0] = if from == 0 { 2 } else { 1 };
        v[1] = from;
        v[2] = to;
        v[4..8].copy_from_slice(&epoch.to_le_bytes());
        v[12] = 123;
        Bytes::from(v)
    }

    #[test]
    fn denied_bad_requests_and_cross_game_join() {
        let mut h = hub();
        let mut bad = hello("a", "", "");
        bad.version = 2;
        denied(&mut h, bad, "VERSION");
        denied(&mut h, hello("no", "", ""), "GAME");
        denied(&mut h, hello("a", "12345 ", ""), "BAD_CODE");
        denied(&mut h, hello("a", "", "resume"), "BAD_CODE");
        let (_, w, _rx) = connect(&mut h, hello("a", "", ""));
        assert_eq!(w.code.len(), 6);
        assert_eq!(w.seat, 0);
        assert_eq!(w.mask, 1);
        assert_ne!(w.epoch, 0);
        denied(&mut h, hello("b", &w.code, ""), "NO_ROOM");
        denied(&mut h, hello("a", &w.code, "bogus"), "BAD_RESUME");
    }

    #[test]
    fn private_and_broadcast_only_reach_members_and_reuse_bytes() {
        let mut h = hub();
        let (host, w, mut rh) = connect(&mut h, hello("a", "", ""));
        let (_, _, mut outside) = connect(&mut h, hello("a", "", ""));
        let (one, first, mut r1) = connect(&mut h, hello("a", &w.code, ""));
        assert_eq!(first.seat, 1);
        assert_ne!(w.resume, first.resume);
        let (_, second, mut r2) = connect(&mut h, hello("a", &w.code, ""));
        assert_eq!(second.seat, 2);
        assert_eq!(welcome(&mut rh).mask, 3);
        assert_eq!(welcome(&mut rh).mask, 7);
        assert_eq!(welcome(&mut r1).resume, first.resume);
        let all = packet(w.epoch, 0, 255, 100);
        h.relay(host, all.clone()).unwrap();
        assert_eq!(all.as_ptr(), r1.try_recv().unwrap().as_ptr());
        assert_eq!(all.as_ptr(), r2.try_recv().unwrap().as_ptr());
        let private = packet(w.epoch, 0, 2, 31);
        h.relay(host, private.clone()).unwrap();
        assert_eq!(private, r2.try_recv().unwrap());
        let input = packet(w.epoch, 1, 0, 13);
        h.relay(one, input.clone()).unwrap();
        assert_eq!(input, rh.try_recv().unwrap());
        assert!(r1.is_empty() && r2.is_empty() && outside.try_recv().is_err());
        assert_eq!(h.relay(one, all), Err("BAD_HEADER"));
    }

    #[test]
    fn resume_replaces_link_and_old_cleanup_is_ignored() {
        let mut h = hub();
        let (old, w, mut rh) = connect(&mut h, hello("b", "", ""));
        let (guest, g, mut rg) = connect(&mut h, hello("b", &w.code, ""));
        let (next, fresh, mut rs) = connect(&mut h, hello("b", &w.code, &w.resume));
        assert_eq!((fresh.epoch, fresh.mask), (w.epoch, 3));
        assert_eq!(welcome(&mut rh).mask, 3);
        assert!(rh.is_closed());
        assert_eq!(welcome(&mut rg).mask, 3);
        h.leave(old, true);
        assert_eq!(h.relay(old, packet(w.epoch, 0, 255, 13)), Err("CLOSED"));
        h.relay(guest, packet(g.epoch, 1, 0, 13)).unwrap();
        assert_eq!(rs.try_recv().unwrap()[12], 123);
        h.leave(next, true);
        assert_eq!(&rg.try_recv().unwrap()[..], b"\x7fROOM_CLOSED");
        assert!(rg.is_closed() && h.rooms.is_empty() && h.links.is_empty());
    }

    #[test]
    fn grace_blocks_seat_theft_then_releases_vacated_seat() {
        let mut h = hub();
        let (_, w, mut rh) = connect(&mut h, hello("b", "", ""));
        let (guest, g, _rx) = connect(&mut h, hello("b", &w.code, ""));
        h.leave(guest, false);
        assert_eq!(welcome(&mut rh).mask, 3);
        let away = welcome(&mut rh);
        assert_eq!((away.mask, away.reserved_mask), (1, 3));
        denied(&mut h, hello("b", &w.code, ""), "FULL");
        let (id, joined, _rx2) = connect(&mut h, hello("b", &w.code, &g.resume));
        assert_eq!(joined.seat, 1);
        h.leave(id, false);
        h.sweep_at(Instant::now() + GRACE);
        assert_eq!(welcome(&mut rh).reserved_mask, 3);
        assert_eq!(welcome(&mut rh).reserved_mask, 3);
        let expired = welcome(&mut rh);
        assert_eq!((expired.mask, expired.reserved_mask), (1, 1));
        denied(&mut h, hello("b", &w.code, &g.resume), "BAD_RESUME");
        let (_, new, _rx3) = connect(&mut h, hello("b", &w.code, ""));
        assert_ne!(g.resume, new.resume);
        assert_eq!(new.seat, 1);
    }

    #[test]
    fn explicit_guest_departure_frees_reservation_immediately() {
        let mut h = hub();
        let (_, w, mut rh) = connect(&mut h, hello("b", "", ""));
        let (guest, _, _rx) = connect(&mut h, hello("b", &w.code, ""));
        assert_eq!(welcome(&mut rh).reserved_mask, 3);
        h.leave(guest, true);
        let gone = welcome(&mut rh);
        assert_eq!((gone.mask, gone.reserved_mask), (1, 1));
    }

    #[test]
    fn host_away_signals_pause_and_expiry_closes_room() {
        let mut h = hub();
        let (id, w, rx) = connect(&mut h, hello("a", "", ""));
        let (guest, g, mut rg) = connect(&mut h, hello("a", &w.code, ""));
        drop(rx);
        h.sweep();
        assert_eq!(welcome(&mut rg).mask, 2);
        assert!(!h.links.contains_key(&id));
        h.relay(guest, packet(g.epoch, 1, 0, 13)).unwrap();
        denied(&mut h, hello("a", &w.code, ""), "HOST_AWAY");
        h.sweep_at(Instant::now() + GRACE);
        assert_eq!(&rg.try_recv().unwrap()[..], b"\x7fROOM_CLOSED");
        denied(&mut h, hello("a", &w.code, &w.resume), "NO_ROOM");
    }

    #[test]
    fn full_queue_detaches_only_the_slow_peer() {
        let mut h = hub();
        let (host, w, mut rh) = connect(&mut h, hello("a", "", ""));
        let (slow, _, _slow_rx) = connect(&mut h, hello("a", &w.code, ""));
        let (_, _, mut fast) = connect(&mut h, hello("a", &w.code, ""));
        let data = packet(w.epoch, 0, 255, 13);
        for _ in 0..4 {
            h.relay(host, data.clone()).unwrap();
            assert_eq!(fast.try_recv().unwrap(), data);
        }
        assert!(!h.links.contains_key(&slow));
        let snapshot = h.snapshot();
        let stats = &snapshot.games["a"];
        assert_eq!(
            (stats.rooms, stats.online, stats.dropped, stats.bytes),
            (1, 2, 1, 91)
        );
        assert_eq!(snapshot.games["b"].bytes, 0);
        assert_eq!(welcome(&mut fast).mask, 5);
        assert_eq!(welcome(&mut rh).mask, 3);
        assert_eq!(welcome(&mut rh).mask, 7);
        assert_eq!(welcome(&mut rh).mask, 5);
    }

    #[test]
    fn monotonic_bucket_and_room_and_global_fanout_cost() {
        let now = Instant::now();
        let mut bucket = Budget::new(now, 60);
        assert!(bucket.take(now, 60));
        assert!(!bucket.take(now, 1));
        assert!(bucket.take(now + Duration::from_millis(500), 30));
        assert!(!bucket.take(now + Duration::from_millis(500), 1));
        let mut h = hub();
        let (host, w, _rh) = connect(&mut h, hello("a", "", ""));
        let (_, _, _r1) = connect(&mut h, hello("a", &w.code, ""));
        let (_, _, _r2) = connect(&mut h, hello("a", &w.code, ""));
        let (_, _, _r3) = connect(&mut h, hello("a", &w.code, ""));
        let data = packet(w.epoch, 0, 255, 16_384);
        h.relay(host, data.clone()).unwrap();
        assert_eq!(h.traffic.credit, 150_000.0 - 3.0 * 16_384.0);
        assert_eq!(h.relay(host, data.clone()), Err("BANDWIDTH"));
        h.traffic = Budget::new(now, 1);
        assert_eq!(h.relay(host, packet(w.epoch, 0, 1, 13)), Err("BANDWIDTH"));
    }
}
