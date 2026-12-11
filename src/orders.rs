use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use time_ns::{Span, Time};

use crate::adapter::Out;
use crate::budget::{Budget, Class};
use crate::event::{Deny, Event, Fault, Fill, Open, OrderEvent, Reject, Report, Ts, Why};
use crate::id::{ClientOrderId, ExecId, VenueOrderId};
use crate::model::{Address, Amend, Caps, Gap, Instrument, Order, OrderKind, Px, Qty, Then, Tif};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Sent,
    Working,
    Unknown,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub order: Order,
    pub state: State,
    pub voi: Option<VenueOrderId>,
    pub filled: Qty,
    pub accepted: bool,
}

impl Entry {
    pub fn leaves(&self) -> Qty {
        self.order.qty - self.filled
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fact {
    Ack {
        coid: ClientOrderId,
        voi: VenueOrderId,
        venue_ts: Option<Time>,
    },
    Nack {
        coid: ClientOrderId,
        code: i64,
        text: String,
        venue_ts: Option<Time>,
    },
    Fill {
        coid: Option<ClientOrderId>,
        fill: Fill,
    },
    Canceled {
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
        venue_ts: Option<Time>,
    },
    Expired {
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
        venue_ts: Option<Time>,
    },
    Amended {
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
        px: Px,
        qty: Qty,
        venue_ts: Option<Time>,
    },
    AmendNack {
        coid: ClientOrderId,
        code: i64,
        text: String,
    },
    CancelNack {
        coid: ClientOrderId,
        code: i64,
        text: String,
    },
    Triggered {
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
        trigger: Px,
        venue_ts: Option<Time>,
    },
}

#[derive(Debug)]
pub struct Gate<'a> {
    pub caps: Caps,
    pub instrument: Option<&'a Instrument>,
    pub ready: bool,
    pub budget: &'a mut Budget,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub stray: u64,
    pub duplicate_fills: u64,
    pub late_fills: u64,
    pub ignored: u64,
    pub unresolved_fills: u64,
}

#[derive(Debug)]
pub struct Orders {
    live: BTreeMap<ClientOrderId, Entry>,
    done: BTreeMap<ClientOrderId, Entry>,
    by_voi: HashMap<VenueOrderId, ClientOrderId>,
    seen: HashSet<ExecId>,
    timeouts: VecDeque<(Time, ClientOrderId)>,
    ack_timeout: Span,
    stats: Stats,
}

fn emit(out: &mut Out, e: OrderEvent) {
    out.emit(Event::Order(e));
}

fn ts(now: Time, venue: Option<Time>) -> Ts {
    Ts { venue, recv: now }
}

fn fault(f: Fault, out: &mut Out) {
    out.close_all(Why::Fault(f));
}

fn accept(e: &mut Entry, now: Time, venue: Option<Time>, out: &mut Out) {
    if e.state == State::Sent || e.state == State::Unknown {
        e.state = State::Working;
    }
    if !e.accepted {
        e.accepted = true;
        emit(
            out,
            OrderEvent::Accepted {
                coid: e.order.coid,
                voi: e.voi,
                ts: ts(now, venue),
            },
        );
    }
}

fn check(o: &Order, caps: Caps, inst: Option<&Instrument>) -> Option<Deny> {
    let Some(inst) = inst.filter(|i| i.id == o.instrument) else {
        return Some(Deny::UnknownInstrument);
    };
    let kind = match o.kind {
        OrderKind::Limit(_) => true,
        OrderKind::Market => caps.kinds.market,
        OrderKind::Stop { .. } => caps.kinds.stop,
        OrderKind::Trail { .. } => caps.kinds.trail,
    };
    let unsupported = !kind
        || (o.tif == Tif::Ioc && !caps.kinds.ioc)
        || (o.tif == Tif::Fok && !caps.kinds.fok)
        || (o.post_only && !caps.flags.post_only)
        || (o.reduce_only && !caps.flags.reduce_only);
    if unsupported {
        return Some(Deny::Unsupported);
    }
    if !px_ok(o, inst.tick) {
        return Some(Deny::BadPx);
    }
    (!qty_ok(o.qty, inst)).then_some(Deny::BadQty)
}

const ONE: Px = Px::lit("1");

fn px_ok(o: &Order, tick: Px) -> bool {
    let ticks = |p: Px| p.is_multiple_of(tick);
    let after = |t: Then| match t {
        Then::Market => true,
        Then::Within(d) => ticks(d) && !d.is_negative(),
    };
    match o.kind {
        OrderKind::Limit(px) => ticks(px),
        OrderKind::Market => !o.post_only,
        OrderKind::Stop {
            trigger,
            on: _,
            then,
        } => !o.post_only && ticks(trigger) && after(then),
        OrderKind::Trail {
            gap,
            step,
            on: _,
            then,
        } => {
            let gap = match gap {
                Gap::Amount(g) => g.is_positive() && ticks(g),
                Gap::Fraction(f) => f.is_positive() && f < ONE,
            };
            !o.post_only && gap && ticks(step) && !step.is_negative() && after(then)
        }
    }
}

fn qty_ok(q: Qty, inst: &Instrument) -> bool {
    q.is_positive() && q >= inst.min_qty && q.is_multiple_of(inst.lot)
}

impl Orders {
    pub fn new(ack_timeout: Span) -> Orders {
        Orders {
            live: BTreeMap::new(),
            done: BTreeMap::new(),
            by_voi: HashMap::new(),
            seen: HashSet::new(),
            timeouts: VecDeque::new(),
            ack_timeout,
            stats: Stats::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn get(&self, coid: ClientOrderId) -> Option<&Entry> {
        self.live.get(&coid).or_else(|| self.done.get(&coid))
    }

    pub fn coid_of(&self, voi: &VenueOrderId) -> Option<ClientOrderId> {
        self.by_voi.get(voi).copied()
    }

    pub fn live(&self) -> impl Iterator<Item = &Entry> {
        self.live.values()
    }

    pub fn any_unknown(&self) -> bool {
        self.live.values().any(|e| e.state == State::Unknown)
    }

    pub fn prune(&mut self) {
        for e in self.done.values() {
            if let Some(v) = e.voi {
                self.by_voi.remove(&v);
            }
        }
        self.done.clear();
        self.seen.clear();
    }

    pub fn submit(&mut self, now: Time, o: Order, g: &mut Gate<'_>, out: &mut Out) -> bool {
        let deny = if !g.ready {
            Some(Deny::NotReady)
        } else if self.get(o.coid).is_some() {
            Some(Deny::Duplicate)
        } else if let Some(d) = check(&o, g.caps, g.instrument) {
            Some(d)
        } else if !g.budget.take(now, Class::Order) {
            Some(Deny::Budget)
        } else {
            None
        };
        if let Some(d) = deny {
            emit(
                out,
                OrderEvent::Rejected {
                    coid: o.coid,
                    reason: Reject::Denied(d),
                    ts: Ts::local(now),
                },
            );
            return false;
        }
        self.live.insert(
            o.coid,
            Entry {
                order: o,
                state: State::Sent,
                voi: None,
                filled: Qty::default(),
                accepted: false,
            },
        );
        self.timeouts.push_back((now + self.ack_timeout, o.coid));
        true
    }

    fn modifiable(&self, coid: ClientOrderId, caps: Caps) -> Result<Entry, Deny> {
        let e = match self.live.get(&coid) {
            Some(e) => *e,
            None if self.done.contains_key(&coid) => return Err(Deny::NotLive),
            None => return Err(Deny::UnknownOrder),
        };
        let addressable = e.voi.is_some() || caps.address == Address::ClientId;
        if e.state == State::Unknown || !addressable {
            return Err(Deny::Pending);
        }
        Ok(e)
    }

    pub fn amend(
        &mut self,
        now: Time,
        coid: ClientOrderId,
        px: Option<Px>,
        qty: Option<Qty>,
        g: &mut Gate<'_>,
        out: &mut Out,
    ) -> Option<Entry> {
        let r = (|| {
            if !g.ready {
                return Err(Deny::NotReady);
            }
            let e = self.modifiable(coid, g.caps)?;
            if g.caps.amend == Amend::No {
                return Err(Deny::Unsupported);
            }
            let inst = g.instrument.ok_or(Deny::UnknownInstrument)?;
            let old = match e.order.kind {
                OrderKind::Limit(p) | OrderKind::Stop { trigger: p, .. } => Some(p),
                OrderKind::Market => return Err(Deny::BadPx),
                OrderKind::Trail { .. } if px.is_some() => return Err(Deny::Unsupported),
                OrderKind::Trail { .. } => None,
            };
            if px.is_some_and(|p| !p.is_multiple_of(inst.tick)) {
                return Err(Deny::BadPx);
            }
            if qty.is_some_and(|q| !qty_ok(q, inst) || q <= e.filled) {
                return Err(Deny::BadQty);
            }
            if px.is_none_or(|p| Some(p) == old) && qty.unwrap_or(e.order.qty) == e.order.qty {
                return Err(Deny::NoChange);
            }
            if !g.budget.take(now, Class::Order) {
                return Err(Deny::Budget);
            }
            Ok(e)
        })();
        r.map_err(|d| {
            emit(
                out,
                OrderEvent::AmendRejected {
                    coid,
                    reason: Reject::Denied(d),
                    ts: Ts::local(now),
                },
            );
        })
        .ok()
    }

    pub fn cancel(
        &mut self,
        now: Time,
        coid: ClientOrderId,
        g: &mut Gate<'_>,
        out: &mut Out,
    ) -> Option<Entry> {
        let r = if g.ready {
            self.modifiable(coid, g.caps)
        } else {
            Err(Deny::NotReady)
        }
        .and_then(|e| {
            if g.budget.take(now, Class::Cancel) {
                Ok(e)
            } else {
                Err(Deny::Budget)
            }
        });
        r.map_err(|d| {
            emit(
                out,
                OrderEvent::CancelRejected {
                    coid,
                    reason: Reject::Denied(d),
                    ts: Ts::local(now),
                },
            );
        })
        .ok()
    }

    pub fn deadline(&self) -> Option<Time> {
        self.timeouts.front().map(|t| t.0)
    }

    pub fn tick(&mut self, now: Time, out: &mut Out) -> bool {
        let mut any = false;
        while let Some(&(at, coid)) = self.timeouts.front() {
            if at > now {
                break;
            }
            self.timeouts.pop_front();
            if let Some(e) = self.live.get_mut(&coid)
                && e.state == State::Sent
            {
                e.state = State::Unknown;
                any = true;
                emit(
                    out,
                    OrderEvent::Unknown {
                        coid,
                        ts: Ts::local(now),
                    },
                );
            }
        }
        any
    }

    pub fn down(&mut self, now: Time, out: &mut Out) {
        for (coid, e) in &mut self.live {
            if e.state == State::Sent {
                e.state = State::Unknown;
                emit(
                    out,
                    OrderEvent::Unknown {
                        coid: *coid,
                        ts: Ts::local(now),
                    },
                );
            }
        }
        self.timeouts.clear();
    }

    fn resolve(
        &self,
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
    ) -> Option<ClientOrderId> {
        coid.filter(|c| self.get(*c).is_some())
            .or_else(|| voi.and_then(|v| self.coid_of(&v)))
    }

    fn entry(&self, coid: ClientOrderId) -> Entry {
        *self.get(coid).expect("resolved")
    }

    fn store(&mut self, e: Entry) {
        let coid = e.order.coid;
        if e.state == State::Done {
            self.live.remove(&coid);
            self.done.insert(coid, e);
        } else {
            self.done.remove(&coid);
            self.live.insert(coid, e);
        }
    }

    fn bind(&mut self, e: &mut Entry, voi: Option<VenueOrderId>, out: &mut Out) -> bool {
        match (e.voi, voi) {
            (_, None) => true,
            (None, Some(v)) => {
                e.voi = Some(v);
                self.by_voi.insert(v, e.order.coid);
                true
            }
            (Some(a), Some(b)) if a == b => true,
            (Some(_), Some(_)) => {
                fault(Fault::VoiChanged(e.order.coid), out);
                false
            }
        }
    }

    pub fn apply(&mut self, fact: Fact, now: Time, out: &mut Out) {
        match fact {
            Fact::Ack {
                coid,
                voi,
                venue_ts,
            } => self.ack(coid, voi, now, venue_ts, out),
            Fact::Nack {
                coid,
                code,
                text,
                venue_ts,
            } => self.nack(coid, Reject::Venue { code, text }, ts(now, venue_ts), out),
            Fact::Fill { coid, fill } => self.fill(coid, fill, now, false, out),
            Fact::Canceled {
                coid,
                voi,
                venue_ts,
            } => self.gone(coid, voi, now, venue_ts, false, out),
            Fact::Expired {
                coid,
                voi,
                venue_ts,
            } => self.gone(coid, voi, now, venue_ts, true, out),
            Fact::Amended {
                coid,
                voi,
                px,
                qty,
                venue_ts,
            } => self.amended(coid, voi, px, qty, ts(now, venue_ts), out),
            Fact::AmendNack { coid, code, text } => {
                let reason = Reject::Venue { code, text };
                self.refused(
                    coid,
                    out,
                    |ts| OrderEvent::AmendRejected { coid, reason, ts },
                    now,
                );
            }
            Fact::CancelNack { coid, code, text } => {
                let reason = Reject::Venue { code, text };
                self.refused(
                    coid,
                    out,
                    |ts| OrderEvent::CancelRejected { coid, reason, ts },
                    now,
                );
            }
            Fact::Triggered {
                coid,
                voi,
                trigger,
                venue_ts,
            } => self.triggered(coid, voi, trigger, ts(now, venue_ts), out),
        }
    }

    fn triggered(
        &mut self,
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
        trigger: Px,
        ts: Ts,
        out: &mut Out,
    ) {
        let Some(c) = self.resolve(coid, voi) else {
            self.stats.stray += 1;
            return;
        };
        let mut e = self.entry(c);
        if e.state == State::Done || !e.order.kind.held() {
            self.stats.ignored += 1;
            return;
        }
        if !self.bind(&mut e, voi, out) {
            return;
        }
        let Some(kind) = e.order.kind.fired(e.order.side, trigger) else {
            fault(Fault::Protocol("trigger out of range"), out);
            return;
        };
        accept(&mut e, ts.recv, ts.venue, out);
        e.order.kind = kind;
        self.store(e);
        emit(
            out,
            OrderEvent::Triggered {
                coid: c,
                trigger,
                ts,
            },
        );
    }

    fn ack(
        &mut self,
        coid: ClientOrderId,
        voi: VenueOrderId,
        now: Time,
        venue_ts: Option<Time>,
        out: &mut Out,
    ) {
        let Some(mut e) = self.get(coid).copied() else {
            self.stats.stray += 1;
            return;
        };
        if !self.bind(&mut e, Some(voi), out) {
            return;
        }
        if e.state == State::Done {
            self.stats.ignored += 1;
        } else {
            accept(&mut e, now, venue_ts, out);
        }
        self.store(e);
    }

    fn nack(&mut self, coid: ClientOrderId, reason: Reject, ts: Ts, out: &mut Out) {
        match self.live.get(&coid).copied() {
            Some(mut e) if !e.accepted => {
                e.state = State::Done;
                self.store(e);
                emit(out, OrderEvent::Rejected { coid, reason, ts });
            }
            Some(_) => self.stats.ignored += 1,
            None => self.stats.stray += 1,
        }
    }

    fn amended(
        &mut self,
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
        px: Px,
        qty: Qty,
        ts: Ts,
        out: &mut Out,
    ) {
        let Some(c) = self.resolve(coid, voi) else {
            self.stats.stray += 1;
            return;
        };
        let mut e = self.entry(c);
        if e.state == State::Done {
            self.stats.ignored += 1;
            return;
        }
        if !self.bind(&mut e, voi, out) {
            return;
        }
        if qty < e.filled {
            fault(Fault::Overfill(c), out);
            return;
        }
        accept(&mut e, ts.recv, ts.venue, out);
        e.order.kind = e.order.kind.amended(px);
        e.order.qty = qty;
        if e.leaves().is_zero() {
            e.state = State::Done;
        }
        self.store(e);
        emit(
            out,
            OrderEvent::Amended {
                coid: c,
                px,
                qty,
                ts,
            },
        );
    }

    fn refused(
        &mut self,
        coid: ClientOrderId,
        out: &mut Out,
        event: impl FnOnce(Ts) -> OrderEvent,
        now: Time,
    ) {
        if self.get(coid).is_some() {
            emit(out, event(Ts::local(now)));
        } else {
            self.stats.stray += 1;
        }
    }

    fn fill(
        &mut self,
        coid: Option<ClientOrderId>,
        fill: Fill,
        now: Time,
        reconciling: bool,
        out: &mut Out,
    ) {
        if !fill.qty.is_positive() {
            fault(Fault::Protocol("fill qty not positive"), out);
            return;
        }
        let Some(c) = self.resolve(coid, fill.voi) else {
            if reconciling {
                self.stats.unresolved_fills += 1;
            } else if self.seen.insert(fill.exec) {
                out.emit(Event::Report(Report::ForeignFill(fill)));
            } else {
                self.stats.duplicate_fills += 1;
            }
            return;
        };
        if !self.seen.insert(fill.exec) {
            self.stats.duplicate_fills += 1;
            return;
        }
        let mut e = self.entry(c);
        if !self.bind(&mut e, fill.voi, out) {
            return;
        }
        let filled = e.filled + fill.qty;
        if filled > e.order.qty {
            fault(Fault::Overfill(c), out);
            return;
        }
        if e.state == State::Done {
            self.stats.late_fills += 1;
        }
        accept(&mut e, now, fill.ts.venue, out);
        e.filled = filled;
        if e.leaves().is_zero() {
            e.state = State::Done;
        }
        self.store(e);
        let fill = Fill {
            voi: e.voi,
            ts: Ts {
                recv: now,
                ..fill.ts
            },
            ..fill
        };
        emit(
            out,
            OrderEvent::Filled {
                coid: c,
                fill,
                leaves: e.leaves(),
            },
        );
    }

    fn gone(
        &mut self,
        coid: Option<ClientOrderId>,
        voi: Option<VenueOrderId>,
        now: Time,
        venue_ts: Option<Time>,
        expired: bool,
        out: &mut Out,
    ) {
        let Some(c) = self.resolve(coid, voi) else {
            self.stats.stray += 1;
            return;
        };
        let mut e = self.entry(c);
        if e.state == State::Done {
            self.stats.ignored += 1;
            return;
        }
        if !self.bind(&mut e, voi, out) {
            return;
        }
        accept(&mut e, now, venue_ts, out);
        e.state = State::Done;
        self.store(e);
        let ts = ts(now, venue_ts);
        emit(
            out,
            if expired {
                OrderEvent::Expired { coid: c, ts }
            } else {
                OrderEvent::Canceled { coid: c, ts }
            },
        );
    }

    pub fn reconcile(
        &mut self,
        open: &[Open],
        fills: impl IntoIterator<Item = (Option<ClientOrderId>, Fill)>,
        now: Time,
        out: &mut Out,
    ) {
        for (coid, f) in fills {
            self.fill(coid, f, now, true, out);
            if !out.close.is_empty() {
                return;
            }
        }
        let mut seen = BTreeSet::new();
        for o in open {
            let Some(c) = self.resolve(o.coid, Some(o.voi)) else {
                if let Some(c) = self.adopt(o, out) {
                    seen.insert(c);
                }
                continue;
            };
            seen.insert(c);
            let mut e = self.entry(c);
            if e.state == State::Done {
                fault(Fault::Protocol("finished order open at venue"), out);
                return;
            }
            if !self.bind(&mut e, Some(o.voi), out) {
                return;
            }
            accept(&mut e, now, None, out);
            if o.filled > e.filled {
                out.emit(Event::Report(Report::FillGap {
                    coid: c,
                    venue: o.filled,
                    ours: e.filled,
                }));
            }
            let changed = o.kind != e.order.kind || o.qty != e.order.qty;
            let px = match o.kind {
                OrderKind::Limit(p) | OrderKind::Stop { trigger: p, .. } => Some(p),
                OrderKind::Market | OrderKind::Trail { .. } => None,
            };
            if let (true, Some(px)) = (changed, px) {
                e.order.kind = o.kind;
                e.order.qty = o.qty;
                emit(
                    out,
                    OrderEvent::Amended {
                        coid: c,
                        px,
                        qty: o.qty,
                        ts: Ts::local(now),
                    },
                );
            }
            self.store(e);
        }
        let missing: Vec<Entry> = self
            .live
            .values()
            .filter(|e| !seen.contains(&e.order.coid))
            .copied()
            .collect();
        for mut e in missing {
            let coid = e.order.coid;
            let ever_at_venue = e.accepted || e.voi.is_some() || e.filled.is_positive();
            e.state = State::Done;
            self.store(e);
            emit(
                out,
                if ever_at_venue {
                    OrderEvent::Canceled {
                        coid,
                        ts: Ts::local(now),
                    }
                } else {
                    OrderEvent::Rejected {
                        coid,
                        reason: Reject::Lost,
                        ts: Ts::local(now),
                    }
                },
            );
        }
        self.timeouts.clear();
    }

    fn adopt(&mut self, o: &Open, out: &mut Out) -> Option<ClientOrderId> {
        let Some(coid) = o.coid else {
            out.emit(Event::Report(Report::Foreign(*o)));
            return None;
        };
        let e = Entry {
            order: Order {
                coid,
                instrument: o.instrument,
                side: o.side,
                qty: o.qty,
                kind: o.kind,
                tif: Tif::Gtc,
                post_only: false,
                reduce_only: false,
            },
            state: State::Working,
            voi: Some(o.voi),
            filled: o.filled,
            accepted: true,
        };
        self.by_voi.insert(o.voi, coid);
        self.store(e);
        out.emit(Event::Report(Report::Adopted(*o)));
        Some(coid)
    }
}
