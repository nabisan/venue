use std::collections::BTreeSet;

use time_ns::{Span, Time};

use crate::adapter::{Chan, Out};
use crate::event::{Event, SessionEvent, Ts, Why};
use crate::model::SubKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Login,
    Syncing,
    Ready,
}

#[derive(Clone, Debug)]
pub struct Session {
    chan: Chan,
    phase: Phase,
    subs: BTreeSet<SubKey>,
    heartbeat: Span,
    last_recv: Time,
    last_ping: Time,
    closing: Option<Why>,
}

impl Session {
    pub fn new(chan: Chan, heartbeat: Span) -> Session {
        assert!(heartbeat > Span::ZERO);
        Session {
            chan,
            phase: Phase::Down,
            subs: BTreeSet::new(),
            heartbeat,
            last_recv: Time::EPOCH,
            last_ping: Time::EPOCH,
            closing: None,
        }
    }

    pub fn chan(&self) -> Chan {
        self.chan
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn ready(&self) -> bool {
        self.phase == Phase::Ready
    }

    pub fn up(&mut self, now: Time, out: &mut Out) {
        self.phase = Phase::Login;
        self.last_recv = now;
        self.last_ping = now;
        self.closing = None;
        out.emit(Event::Session(SessionEvent::Up { ts: Ts::local(now) }));
    }

    pub fn down(&mut self, now: Time, link_why: &str, out: &mut Out) {
        self.phase = Phase::Down;
        let why = self
            .closing
            .take()
            .unwrap_or_else(|| Why::Link(link_why.to_owned()));
        out.emit(Event::Session(SessionEvent::Down {
            why,
            ts: Ts::local(now),
        }));
    }

    pub fn syncing(&mut self, now: Time, out: &mut Out) {
        self.phase = Phase::Syncing;
        out.emit(Event::Session(SessionEvent::Syncing { ts: Ts::local(now) }));
    }

    pub fn set_ready(&mut self, now: Time, out: &mut Out) {
        self.phase = Phase::Ready;
        out.emit(Event::Session(SessionEvent::Ready { ts: Ts::local(now) }));
    }

    pub fn close(&mut self, why: Why, out: &mut Out) {
        if self.closing.is_none() && self.phase != Phase::Down {
            self.closing = Some(why.clone());
            out.close(self.chan, why);
        }
    }

    pub fn recv(&mut self, now: Time) {
        self.last_recv = self.last_recv.max(now);
    }

    pub fn tick(&mut self, now: Time, out: &mut Out) -> bool {
        if self.phase == Phase::Down || self.closing.is_some() {
            return false;
        }
        if now >= self.last_recv + self.heartbeat * 2 {
            self.close(Why::Heartbeat, out);
            return false;
        }
        if now >= self.last_ping + self.heartbeat {
            self.last_ping = now;
            return true;
        }
        false
    }

    pub fn deadline(&self) -> Option<Time> {
        if self.phase == Phase::Down || self.closing.is_some() {
            return None;
        }
        Some((self.last_ping + self.heartbeat).min(self.last_recv + self.heartbeat * 2))
    }

    pub fn subscribe(&mut self, key: SubKey) -> bool {
        self.subs.insert(key)
    }

    pub fn unsubscribe(&mut self, key: &SubKey) -> bool {
        self.subs.remove(key)
    }

    pub fn subscribed(&self, key: &SubKey) -> bool {
        self.subs.contains(key)
    }

    pub fn subs(&self) -> impl Iterator<Item = &SubKey> {
        self.subs.iter()
    }
}
