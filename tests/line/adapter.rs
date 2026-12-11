use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::str::SplitWhitespace;

use fixed::{Fixed, ParseError};
use time_ns::Time;
use venue::book::{Seq, Sequencer};
use venue::budget::{Budget, Class};
use venue::orders::{Fact, Gate, Orders};
use venue::session::{Phase, Session};
use venue::suite::{Settings, VENUE};
use venue::{
    Adapter, Address, Amend, Caps, Chan, ClientOrderId, Close, Command, Event, ExecId, Fault, Fill,
    Flags, Frame, Funds, Instrument, InstrumentId, Kinds, Level, Link, Liquidity, MarketEvent,
    Open, OrderKind, Out, Pos, Reply, Report, Sep, Side, Snapshot, Stream, SubKey, Symbol, Tag,
    Tif, TradeId, Ts, VenueOrderId, Why,
};

pub(crate) const CAPS: Caps = Caps {
    kinds: Kinds {
        market: true,
        ioc: true,
        fok: true,
        stop: false,
        trail: false,
    },
    flags: Flags {
        post_only: true,
        reduce_only: true,
    },
    amend: Amend::InPlace,
    address: Address::ClientId,
    cancel_all: true,
    sep: Sep::Dot,
};

pub(crate) const CHAN: Chan = Chan(0);

#[derive(Clone, Copy, Debug)]
enum Pending {
    New(ClientOrderId),
    Amend(ClientOrderId),
    Cancel(ClientOrderId),
    CancelAll,
    Sync,
    Snapshot,
}

#[derive(Debug)]
pub(crate) struct Line {
    tag: Tag,
    instruments: BTreeMap<InstrumentId, Instrument>,
    orders: Orders,
    session: Session,
    budget: Budget,
    books: Sequencer,
    req: u64,
    pending: BTreeMap<u64, Pending>,
    opens: Vec<Open>,
    fills: Vec<(Option<ClientOrderId>, Fill)>,
    label: String,
    snapshot: u64,
    held: Vec<Pos>,
    funds: Vec<Funds>,
}

#[derive(Debug)]
struct Bad(Fault);

impl From<ParseError> for Bad {
    fn from(e: ParseError) -> Bad {
        Bad(match e {
            ParseError::TooManyDecimals => Fault::Precision,
            _ => Fault::Unparseable,
        })
    }
}

fn bad<T>() -> Result<T, Bad> {
    Err(Bad(Fault::Unparseable))
}

struct Words<'a>(SplitWhitespace<'a>);

impl<'a> Words<'a> {
    fn word(&mut self) -> Result<&'a str, Bad> {
        self.0.next().ok_or(Bad(Fault::Unparseable))
    }

    fn rest(self) -> String {
        self.0.collect::<Vec<_>>().join(" ")
    }

    fn u64(&mut self) -> Result<u64, Bad> {
        self.word()?.parse().or_else(|_| bad())
    }

    fn i64(&mut self) -> Result<i64, Bad> {
        self.word()?.parse().or_else(|_| bad())
    }

    fn fixed(&mut self) -> Result<Fixed<9>, Bad> {
        Ok(Fixed::parse(self.word()?)?)
    }

    fn opt_fixed(&mut self) -> Result<Option<Fixed<9>>, Bad> {
        match self.word()? {
            "-" => Ok(None),
            w => Ok(Some(Fixed::parse(w)?)),
        }
    }

    fn side(&mut self) -> Result<Side, Bad> {
        match self.word()? {
            "b" => Ok(Side::Buy),
            "s" => Ok(Side::Sell),
            _ => bad(),
        }
    }

    fn symbol(&mut self) -> Result<Symbol, Bad> {
        Symbol::new(self.word()?).ok_or(Bad(Fault::Unparseable))
    }

    fn instrument(&mut self) -> Result<InstrumentId, Bad> {
        let symbol = Symbol::new(self.word()?).ok_or(Bad(Fault::Unparseable))?;
        Ok(InstrumentId {
            venue: VENUE,
            symbol,
        })
    }

    fn voi(&mut self) -> Result<VenueOrderId, Bad> {
        VenueOrderId::new(self.word()?).ok_or(Bad(Fault::Unparseable))
    }

    fn label(&mut self) -> Result<&'a str, Bad> {
        self.word()
    }
}

fn gate<'a>(
    instruments: &'a BTreeMap<InstrumentId, Instrument>,
    session: &Session,
    budget: &'a mut Budget,
    instrument: Option<InstrumentId>,
) -> Gate<'a> {
    Gate {
        caps: CAPS,
        instrument: instrument.and_then(|i| instruments.get(&i)),
        ready: session.ready(),
        budget,
    }
}

fn side(s: Side) -> char {
    match s {
        Side::Buy => 'b',
        Side::Sell => 's',
    }
}

fn stream(s: Stream) -> char {
    match s {
        Stream::Quotes => 'q',
        Stream::Trades => 't',
        Stream::Book { .. } => 'k',
    }
}

impl Line {
    pub(crate) fn new(s: &Settings, instruments: &[Instrument]) -> Line {
        Line {
            tag: s.tag,
            instruments: instruments.iter().map(|i| (i.id, *i)).collect(),
            orders: Orders::new(s.ack_timeout),
            session: Session::new(CHAN, s.heartbeat),
            budget: s.budget,
            books: Sequencer::default(),
            req: 0,
            pending: BTreeMap::new(),
            opens: Vec::new(),
            fills: Vec::new(),
            label: String::new(),
            snapshot: 0,
            held: Vec::new(),
            funds: Vec::new(),
        }
    }

    fn request(&mut self, p: Pending) -> u64 {
        self.req += 1;
        self.pending.insert(self.req, p);
        self.req
    }

    fn label_of(&mut self, coid: ClientOrderId) -> &str {
        self.label.clear();
        self.tag.label(Sep::Dot, coid, &mut self.label);
        &self.label
    }

    fn coid(&self, label: &str) -> Option<ClientOrderId> {
        self.tag.parse(Sep::Dot, label)
    }

    fn sync(&mut self, now: Time, out: &mut Out) {
        self.session.syncing(now, out);
        self.opens.clear();
        self.fills.clear();
        let r = self.request(Pending::Sync);
        out.frames
            .text(CHAN, |b| write!(b, "sync {r}").expect("String write"));
    }

    fn subscribe(&mut self, k: SubKey, out: &mut Out) {
        if let Stream::Book { .. } = k.stream {
            self.books.reset(k);
        }
        out.frames.text(CHAN, |b| {
            write!(b, "sub {} {}", k.instrument, stream(k.stream)).expect("String write");
        });
    }

    fn submit(&mut self, now: Time, o: venue::Order, out: &mut Out) {
        let mut g = gate(
            &self.instruments,
            &self.session,
            &mut self.budget,
            Some(o.instrument),
        );
        if !self.orders.submit(now, o, &mut g, out) {
            return;
        }
        let r = self.request(Pending::New(o.coid));
        let label = self.label_of(o.coid).to_owned();
        out.frames.text(CHAN, |b| {
            write!(
                b,
                "new {r} {label} {} {} {} ",
                o.instrument,
                side(o.side),
                o.qty
            )
            .expect("String write");
            match o.kind {
                OrderKind::Limit(px) => write!(b, "{px}"),
                OrderKind::Market => b.write_str("mkt"),
                OrderKind::Stop { .. } | OrderKind::Trail { .. } => {
                    unreachable!("denied by the caps")
                }
            }
            .expect("String write");
            let tif = match o.tif {
                Tif::Gtc => "gtc",
                Tif::Ioc => "ioc",
                Tif::Fok => "fok",
            };
            let flags = match (o.post_only, o.reduce_only) {
                (false, false) => "-",
                (true, false) => "p",
                (false, true) => "r",
                (true, true) => "pr",
            };
            write!(b, " {tif} {flags}").expect("String write");
        });
    }

    fn on_frame(&mut self, now: Time, s: &str, out: &mut Out) -> Result<(), Bad> {
        let mut w = Words(s.split_whitespace());
        let tag = w.word()?;
        match tag {
            "ack" | "nack" | "amended" | "canceled" | "canceledall" | "closed" | "fill" => {
                self.order_frame(now, tag, w, out)
            }
            "book" | "trade" | "quote" => self.market_frame(now, tag, w, out),
            _ => self.session_frame(now, tag, w, out),
        }
    }

    fn session_frame(
        &mut self,
        now: Time,
        tag: &str,
        mut w: Words<'_>,
        out: &mut Out,
    ) -> Result<(), Bad> {
        match tag {
            "welcome" => {
                let keys: Vec<SubKey> = self.session.subs().copied().collect();
                for k in keys {
                    self.subscribe(k, out);
                }
                self.sync(now, out);
            }
            "pong" => {}
            "sopen" => {
                w.u64()?;
                let voi = w.voi()?;
                let coid = self.coid(w.label()?);
                let instrument = w.instrument()?;
                let side = w.side()?;
                let qty = w.fixed()?;
                let px = w.fixed()?;
                let filled = w.fixed()?;
                self.opens.push(Open {
                    coid,
                    voi,
                    instrument,
                    side,
                    kind: OrderKind::Limit(px),
                    qty,
                    filled,
                });
            }
            "sfill" => {
                w.u64()?;
                let f = self.fill(now, &mut w)?;
                self.fills.push(f);
            }
            "apos" => {
                w.u64()?;
                self.held.push(Pos {
                    instrument: w.instrument()?,
                    qty: w.fixed()?,
                    avg_px: w.fixed()?,
                });
            }
            "afunds" => {
                w.u64()?;
                self.funds.push(Funds {
                    asset: w.symbol()?,
                    cash: w.fixed()?,
                    unsettled: w.fixed()?,
                });
            }
            "accounted" => {
                let positions = std::mem::take(&mut self.held);
                let balances = std::mem::take(&mut self.funds);
                if let Some(Pending::Snapshot) = self.pending.remove(&w.u64()?) {
                    self.snapshot += 1;
                    out.emit(Event::Report(Report::Snapshot(Snapshot {
                        id: self.snapshot,
                        ts: Ts::local(now),
                        positions,
                        balances,
                    })));
                }
            }
            "synced" => {
                if let Some(Pending::Sync) = self.pending.remove(&w.u64()?) {
                    let opens = std::mem::take(&mut self.opens);
                    let fills = std::mem::take(&mut self.fills);
                    self.orders.reconcile(&opens, fills, now, out);
                    if out.close.is_empty() {
                        self.session.set_ready(now, out);
                    }
                }
            }
            _ => return bad(),
        }
        Ok(())
    }

    fn order_frame(
        &mut self,
        now: Time,
        tag: &str,
        mut w: Words<'_>,
        out: &mut Out,
    ) -> Result<(), Bad> {
        match tag {
            "ack" => {
                let r = w.u64()?;
                let voi = w.voi()?;
                if let Some(Pending::New(coid)) = self.pending.remove(&r) {
                    self.orders.apply(
                        Fact::Ack {
                            coid,
                            voi,
                            venue_ts: None,
                        },
                        now,
                        out,
                    );
                }
            }
            "nack" => {
                let r = w.u64()?;
                let code = w.i64()?;
                let text = w.rest();
                let fact = match self.pending.remove(&r) {
                    Some(Pending::New(coid)) => Fact::Nack {
                        coid,
                        code,
                        text,
                        venue_ts: None,
                    },
                    Some(Pending::Amend(coid)) => Fact::AmendNack { coid, code, text },
                    Some(Pending::Cancel(coid)) => Fact::CancelNack { coid, code, text },
                    Some(Pending::CancelAll | Pending::Snapshot) | None => return Ok(()),
                    Some(Pending::Sync) => return Err(Bad(Fault::Protocol("sync refused"))),
                };
                self.orders.apply(fact, now, out);
            }
            "amended" => {
                let r = w.u64()?;
                let voi = w.voi()?;
                let px = w.fixed()?;
                let qty = w.fixed()?;
                if let Some(Pending::Amend(coid)) = self.pending.remove(&r) {
                    self.orders.apply(
                        Fact::Amended {
                            coid: Some(coid),
                            voi: Some(voi),
                            px,
                            qty,
                            venue_ts: None,
                        },
                        now,
                        out,
                    );
                }
            }
            "canceled" => {
                let r = w.u64()?;
                let voi = w.voi()?;
                if let Some(Pending::Cancel(coid)) = self.pending.remove(&r) {
                    self.orders.apply(
                        Fact::Canceled {
                            coid: Some(coid),
                            voi: Some(voi),
                            venue_ts: None,
                        },
                        now,
                        out,
                    );
                }
            }
            "canceledall" => {
                self.pending.remove(&w.u64()?);
            }
            "closed" => {
                let voi = w.voi()?;
                let coid = self.coid(w.label()?);
                let fact = match w.word()? {
                    "c" => Fact::Canceled {
                        coid,
                        voi: Some(voi),
                        venue_ts: None,
                    },
                    "e" => Fact::Expired {
                        coid,
                        voi: Some(voi),
                        venue_ts: None,
                    },
                    _ => return bad(),
                };
                self.orders.apply(fact, now, out);
            }
            "fill" => {
                let (coid, fill) = self.fill(now, &mut w)?;
                self.orders.apply(Fact::Fill { coid, fill }, now, out);
            }
            _ => return bad(),
        }
        Ok(())
    }

    fn market_frame(
        &mut self,
        now: Time,
        tag: &str,
        mut w: Words<'_>,
        out: &mut Out,
    ) -> Result<(), Bad> {
        match tag {
            "book" => self.book(now, &mut w, out)?,
            "trade" => {
                let instrument = w.instrument()?;
                let id = TradeId::new(w.word()?).ok_or(Bad(Fault::Unparseable))?;
                let px = w.fixed()?;
                let qty = w.fixed()?;
                let aggressor = Some(w.side()?);
                let key = SubKey {
                    instrument,
                    stream: Stream::Trades,
                };
                if self.session.subscribed(&key) {
                    out.emit(Event::Market(MarketEvent::Trade {
                        instrument,
                        id,
                        px,
                        qty,
                        aggressor,
                        ts: Ts::local(now),
                    }));
                }
            }
            "quote" => {
                let instrument = w.instrument()?;
                let bid = w.opt_fixed()?.zip(w.opt_fixed()?);
                let ask = w.opt_fixed()?.zip(w.opt_fixed()?);
                let key = SubKey {
                    instrument,
                    stream: Stream::Quotes,
                };
                if self.session.subscribed(&key) {
                    out.emit(Event::Market(MarketEvent::Quote {
                        instrument,
                        bid,
                        ask,
                        ts: Ts::local(now),
                    }));
                }
            }
            _ => return bad(),
        }
        Ok(())
    }

    fn fill(&self, now: Time, w: &mut Words<'_>) -> Result<(Option<ClientOrderId>, Fill), Bad> {
        let voi = w.voi()?;
        let coid = self.coid(w.label()?);
        let exec = ExecId::new(w.word()?).ok_or(Bad(Fault::Unparseable))?;
        let instrument = w.instrument()?;
        let side = w.side()?;
        let qty = w.fixed()?;
        let px = w.fixed()?;
        let fee = w.fixed()?;
        let liquidity = match w.word()? {
            "m" => Liquidity::Maker,
            "t" => Liquidity::Taker,
            _ => return bad(),
        };
        let fee_asset = self
            .instruments
            .get(&instrument)
            .map_or(instrument.symbol, |i| i.settle);
        Ok((
            coid,
            Fill {
                instrument,
                side,
                voi: Some(voi),
                exec,
                px,
                qty,
                fee,
                fee_asset,
                liquidity,
                ts: Ts::local(now),
            },
        ))
    }

    fn book(&mut self, now: Time, w: &mut Words<'_>, out: &mut Out) -> Result<(), Bad> {
        let instrument = w.instrument()?;
        let prev = w.u64()?;
        let seq = w.u64()?;
        let snapshot = match w.word()? {
            "s" => true,
            "d" => false,
            _ => return bad(),
        };
        let mut levels = Vec::new();
        while let Some(s) = w.0.next() {
            let side = match s {
                "b" => Side::Buy,
                "s" => Side::Sell,
                _ => return bad(),
            };
            levels.push(Level {
                side,
                px: w.fixed()?,
                qty: w.fixed()?,
            });
        }
        let Some(key) = self
            .session
            .subs()
            .find(|k| k.instrument == instrument && matches!(k.stream, Stream::Book { .. }))
            .copied()
        else {
            return Ok(());
        };
        let emit = if snapshot {
            self.books.snapshot(key, seq);
            true
        } else {
            match self.books.delta(key, prev, seq) {
                Seq::InOrder => true,
                Seq::Gap => {
                    out.emit(Event::Market(MarketEvent::Gap {
                        key,
                        ts: Ts::local(now),
                    }));
                    self.subscribe(key, out);
                    false
                }
                Seq::Stale | Seq::Syncing => false,
            }
        };
        if emit {
            out.emit(Event::Market(MarketEvent::Book {
                instrument,
                seq,
                snapshot,
                levels,
                ts: Ts::local(now),
            }));
        }
        Ok(())
    }
}

impl Adapter for Line {
    fn caps(&self) -> Caps {
        CAPS
    }

    fn channels(&self) -> &[Chan] {
        &[CHAN]
    }

    fn command(&mut self, now: Time, cmd: Command, out: &mut Out) {
        match cmd {
            Command::Submit(o) => self.submit(now, o, out),
            Command::Amend { coid, px, qty } => {
                let inst = self.orders.get(coid).map(|e| e.order.instrument);
                let mut g = gate(&self.instruments, &self.session, &mut self.budget, inst);
                let Some(e) = self.orders.amend(now, coid, px, qty, &mut g, out) else {
                    return;
                };
                let OrderKind::Limit(old) = e.order.kind else {
                    return;
                };
                let r = self.request(Pending::Amend(coid));
                let label = self.label_of(coid).to_owned();
                let px = px.unwrap_or(old);
                let qty = qty.unwrap_or(e.order.qty);
                out.frames.text(CHAN, |b| {
                    write!(b, "amend {r} {label} {px} {qty}").expect("String write");
                });
            }
            Command::Cancel { coid } => {
                let inst = self.orders.get(coid).map(|e| e.order.instrument);
                let mut g = gate(&self.instruments, &self.session, &mut self.budget, inst);
                if self.orders.cancel(now, coid, &mut g, out).is_none() {
                    return;
                }
                let r = self.request(Pending::Cancel(coid));
                let label = self.label_of(coid).to_owned();
                out.frames.text(CHAN, |b| {
                    write!(b, "cancel {r} {label}").expect("String write");
                });
            }
            Command::CancelAll { instrument } => {
                if !self.session.ready() || !self.budget.take(now, Class::Cancel) {
                    return;
                }
                let r = self.request(Pending::CancelAll);
                out.frames.text(CHAN, |b| {
                    match instrument {
                        Some(i) => write!(b, "cancelall {r} {i}"),
                        None => write!(b, "cancelall {r} -"),
                    }
                    .expect("String write");
                });
            }
            Command::Subscribe(k) => {
                let live = matches!(self.session.phase(), Phase::Syncing | Phase::Ready);
                if self.session.subscribe(k) && live {
                    self.subscribe(k, out);
                }
            }
            Command::Snapshot => {
                if !self.session.ready() {
                    return;
                }
                let r = self.request(Pending::Snapshot);
                out.frames
                    .text(CHAN, |b| write!(b, "account {r}").expect("String write"));
            }
            Command::Unsubscribe(k) => {
                let live = matches!(self.session.phase(), Phase::Syncing | Phase::Ready);
                self.books.remove(&k);
                if self.session.unsubscribe(&k) && live {
                    out.frames.text(CHAN, |b| {
                        write!(b, "unsub {} {}", k.instrument, stream(k.stream))
                            .expect("String write");
                    });
                }
            }
        }
    }

    fn frame(&mut self, now: Time, _: Chan, f: Frame<'_>, out: &mut Out) {
        self.session.recv(now);
        let Frame::Text(s) = f else {
            self.session.close(Why::Fault(Fault::Unparseable), out);
            return;
        };
        if let Err(Bad(fault)) = self.on_frame(now, s, out) {
            self.session.close(Why::Fault(fault), out);
        }
        let all = out.close.iter().find_map(|c| match c {
            Close::All(why) => Some(why.clone()),
            Close::Chan(..) => None,
        });
        if let Some(why) = all {
            self.session.close(why, out);
        }
    }

    fn link(&mut self, now: Time, _: Chan, link: &Link, out: &mut Out) {
        match link {
            Link::Up => {
                self.session.up(now, out);
                out.frames.text(CHAN, |b| b.push_str("login"));
            }
            Link::Down { why } => {
                self.orders.down(now, out);
                self.session.down(now, why, out);
                self.pending.clear();
                self.books.clear();
                self.held.clear();
                self.funds.clear();
            }
        }
    }

    fn reply(&mut self, _: Time, _: u64, _: Reply<'_>, out: &mut Out) {
        self.session
            .close(Why::Fault(Fault::Protocol("no requests")), out);
    }

    fn tick(&mut self, now: Time, out: &mut Out) {
        if self.orders.tick(now, out) && self.session.ready() {
            self.sync(now, out);
        }
        if self.session.tick(now, out) {
            out.frames.text(CHAN, |b| b.push_str("ping"));
        }
    }

    fn deadline(&self) -> Option<Time> {
        match (self.orders.deadline(), self.session.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}
