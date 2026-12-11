use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::{self, Write as _};
use std::mem;

use fixed::Fixed;
use time_ns::{Span, Time};

use crate::adapter::{Adapter, Answer, Chan, Close, Frame, Frames, InputRef, Link, Out, Request};
use crate::budget::Budget;
use crate::event::{
    AccountEvent, Deny, Event, Funds, Level, MarketEvent, OrderEvent, Reject, Report, SessionEvent,
    Why,
};
use crate::id::{ClientOrderId, ExecId, InstrumentId, Sep, Symbol, Tag, Text, VenueId};
use crate::mock::{Exchange, Note, Plan, Target};
use crate::model::{
    Amend, Basis, Caps, Command, Gap, Instrument, InstrumentKind, Liquidity, Margin, Order,
    OrderKind, Px, Qty, Right, Side, Stream, SubKey, Then, Tif, Value,
};

pub const VENUE: VenueId = VenueId(1);

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub ack_timeout: Span,
    pub heartbeat: Span,
    pub budget: Budget,
    pub tag: Tag,
}

pub fn settings() -> Settings {
    Settings {
        ack_timeout: Span::seconds(2),
        heartbeat: Span::seconds(5),
        budget: Budget::new(5, Span::milliseconds(200), 1),
        tag: Tag::new("t").expect("tag"),
    }
}

fn sym(s: &str) -> Symbol {
    Symbol::new(s).expect("symbol")
}

pub fn perp() -> InstrumentId {
    InstrumentId {
        venue: VENUE,
        symbol: sym("BTC-PERP"),
    }
}

pub fn option() -> InstrumentId {
    InstrumentId {
        venue: VENUE,
        symbol: sym("BTC-29JAN27-100000-C"),
    }
}

pub fn instruments() -> Vec<Instrument> {
    vec![
        Instrument {
            id: perp(),
            kind: InstrumentKind::Perp,
            tick: Px::lit("0.5"),
            lot: Qty::lit("10"),
            min_qty: Qty::lit("10"),
            value: Value::Inverse(Fixed::lit("1")),
            margin: Margin::Variation,
            base: sym("BTC"),
            quote: sym("USD"),
            settle: sym("BTC"),
            expiry: None,
        },
        Instrument {
            id: option(),
            kind: InstrumentKind::Option {
                strike: Px::lit("100000"),
                right: Right::Call,
            },
            tick: Px::lit("0.0005"),
            lot: Qty::lit("0.1"),
            min_qty: Qty::lit("0.1"),
            value: Value::Linear(Fixed::lit("1")),
            margin: Margin::Premium,
            base: sym("BTC"),
            quote: sym("BTC"),
            settle: sym("BTC"),
            expiry: Some(Time::from_unix_ns(1_801_382_400_000_000_000)),
        },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    Unparseable,
    Precision,
}

pub trait Sim {
    fn link_up(&mut self, ex: &mut Exchange);
    fn frame(&mut self, ex: &mut Exchange, now: Time, chan: Chan, f: Frame<'_>, out: &mut Frames);
    fn request(&mut self, ex: &mut Exchange, now: Time, r: &Request) -> Answer;
    fn note(&mut self, ex: &Exchange, now: Time, n: &Note, out: &mut Frames);
    fn bad(&mut self, ex: &Exchange, b: Bad, out: &mut Frames);
}

pub trait Fixture {
    type A: Adapter;
    type S: Sim;
    fn adapter(&self, s: &Settings, instruments: &[Instrument]) -> Self::A;
    fn sim(&self, s: &Settings) -> Self::S;
}

#[derive(Clone, Debug)]
pub enum Step {
    Connect,
    Disconnect,
    Restart,
    Mute,
    Cmd(Command),
    Plan(Plan),
    Fill(u64, &'static str, &'static str),
    Redeliver,
    VenueCancel(u64),
    Expire(u64),
    Forget(u64),
    Foreign(Side, &'static str, &'static str),
    CancelOnDisconnect,
    Book(Vec<(Side, &'static str, &'static str)>),
    BookLost,
    Trade(&'static str, &'static str),
    Quote(&'static str, &'static str),
    Bad(Bad),
    Advance(i64),
    Funds(&'static str, &'static str, &'static str),
}

#[derive(Debug)]
pub struct Scenario {
    pub name: &'static str,
    pub needs: fn(Caps) -> bool,
    pub steps: Vec<Step>,
    pub expect: &'static str,
}

fn sc(name: &'static str, needs: fn(Caps) -> bool, steps: Vec<Step>) -> Scenario {
    let expect = EXPECT
        .iter()
        .find(|(n, _)| *n == name)
        .map_or("", |(_, e)| e);
    Scenario {
        name,
        needs,
        steps,
        expect,
    }
}

fn order(coid: u64, side: Side, px: &str, qty: &str) -> Order {
    Order {
        coid: ClientOrderId(coid),
        instrument: perp(),
        side,
        qty: Qty::lit(qty),
        kind: OrderKind::Limit(Px::lit(px)),
        tif: Tif::Gtc,
        post_only: false,
        reduce_only: false,
    }
}

pub fn buy(coid: u64, px: &str, qty: &str) -> Step {
    Step::Cmd(Command::Submit(order(coid, Side::Buy, px, qty)))
}

pub fn sell(coid: u64, px: &str, qty: &str) -> Step {
    Step::Cmd(Command::Submit(order(coid, Side::Sell, px, qty)))
}

pub fn ioc(coid: u64, px: &str, qty: &str) -> Step {
    Step::Cmd(Command::Submit(Order {
        tif: Tif::Ioc,
        ..order(coid, Side::Buy, px, qty)
    }))
}

pub fn amend(coid: u64, px: Option<&str>, qty: Option<&str>) -> Step {
    Step::Cmd(Command::Amend {
        coid: ClientOrderId(coid),
        px: px.map(Px::lit),
        qty: qty.map(Qty::lit),
    })
}

pub fn cancel(coid: u64) -> Step {
    Step::Cmd(Command::Cancel {
        coid: ClientOrderId(coid),
    })
}

pub fn sub(stream: Stream) -> Step {
    Step::Cmd(Command::Subscribe(SubKey {
        instrument: perp(),
        stream,
    }))
}

pub fn unsub(stream: Stream) -> Step {
    Step::Cmd(Command::Unsubscribe(SubKey {
        instrument: perp(),
        stream,
    }))
}

fn nack(code: i64, text: &'static str) -> Step {
    Step::Plan(Plan::Nack { code, text })
}

fn any(_: Caps) -> bool {
    true
}

fn amends(c: Caps) -> bool {
    c.amend == Amend::InPlace
}

fn no_amends(c: Caps) -> bool {
    c.amend == Amend::No
}

fn ioc_ok(c: Caps) -> bool {
    c.kinds.ioc
}

fn cancel_all_ok(c: Caps) -> bool {
    c.cancel_all
}

fn no_stops(c: Caps) -> bool {
    !c.kinds.stop
}

fn no_trails(c: Caps) -> bool {
    !c.kinds.trail
}

fn held(coid: u64, kind: OrderKind) -> Step {
    Step::Cmd(Command::Submit(Order {
        kind,
        ..order(coid, Side::Sell, "100", "10")
    }))
}

const BOOK: Stream = Stream::Book { depth: 10 };

fn fills() -> Vec<Scenario> {
    use Step::{Advance, Connect, Expire, Fill, Redeliver, VenueCancel};
    vec![
        sc("ack", any, vec![Connect, buy(1, "100", "10")]),
        sc(
            "nack",
            any,
            vec![
                Connect,
                nack(10_009, "not_enough_funds"),
                buy(1, "100", "10"),
            ],
        ),
        sc(
            "fill before ack",
            any,
            vec![
                Connect,
                Step::Plan(Plan::Silent),
                buy(1, "100", "10"),
                Fill(1, "100", "10"),
                Advance(3000),
            ],
        ),
        sc(
            "duplicate fill",
            any,
            vec![
                Connect,
                buy(1, "100", "20"),
                Fill(1, "100", "10"),
                Redeliver,
            ],
        ),
        sc(
            "partial fills",
            any,
            vec![
                Connect,
                buy(1, "100", "30"),
                Fill(1, "100", "10"),
                Fill(1, "99.5", "20"),
            ],
        ),
        sc(
            "fill after cancel",
            any,
            vec![
                Connect,
                buy(1, "100", "20"),
                cancel(1),
                Fill(1, "100", "10"),
            ],
        ),
        sc(
            "venue cancel and expiry",
            any,
            vec![
                Connect,
                buy(1, "100", "10"),
                buy(2, "100", "10"),
                VenueCancel(1),
                Expire(2),
            ],
        ),
        sc("ioc expires", ioc_ok, vec![Connect, ioc(1, "100", "10")]),
    ]
}

fn modifies() -> Vec<Scenario> {
    use Step::{Connect, Fill};
    vec![
        sc(
            "amend",
            amends,
            vec![
                Connect,
                buy(1, "100", "20"),
                amend(1, Some("100.5"), None),
                amend(1, None, Some("30")),
                nack(10_041, "price_too_far"),
                amend(1, Some("120"), None),
                amend(1, Some("100.5"), None),
                amend(1, Some("100.25"), None),
                Fill(1, "100.5", "10"),
                amend(1, None, Some("10")),
            ],
        ),
        sc(
            "amend unsupported",
            no_amends,
            vec![Connect, buy(1, "100", "20"), amend(1, Some("100.5"), None)],
        ),
        sc(
            "cancel too late",
            any,
            vec![
                Connect,
                buy(1, "100", "10"),
                buy(2, "100", "10"),
                Fill(1, "100", "10"),
                cancel(1),
                nack(11_044, "not_open_order"),
                cancel(2),
                cancel(9),
            ],
        ),
        sc(
            "cancel all",
            cancel_all_ok,
            vec![
                Connect,
                buy(1, "100", "10"),
                buy(2, "99", "10"),
                Step::Cmd(Command::CancelAll { instrument: None }),
            ],
        ),
    ]
}

fn checks() -> Vec<Scenario> {
    use Step::{Advance, Connect};
    vec![
        sc(
            "silent venue, order found",
            any,
            vec![
                Connect,
                Step::Plan(Plan::Silent),
                buy(1, "100", "10"),
                Advance(3000),
            ],
        ),
        sc(
            "silent venue, order lost",
            any,
            vec![
                Connect,
                Step::Plan(Plan::Lose),
                buy(1, "100", "10"),
                buy(2, "100", "10"),
                Advance(3000),
            ],
        ),
        sc(
            "denied before the wire",
            any,
            vec![
                Connect,
                buy(1, "100", "10"),
                buy(1, "100", "10"),
                buy(2, "100.3", "10"),
                buy(3, "100", "15"),
                buy(4, "100", "0"),
                Step::Cmd(Command::Submit(Order {
                    instrument: InstrumentId {
                        venue: VENUE,
                        symbol: sym("ETH-PERP"),
                    },
                    ..order(5, Side::Buy, "100", "10")
                })),
                Step::Cmd(Command::Submit(Order {
                    kind: OrderKind::Market,
                    post_only: true,
                    ..order(6, Side::Buy, "100", "10")
                })),
            ],
        ),
        sc(
            "budget",
            any,
            vec![
                Connect,
                buy(1, "100", "10"),
                buy(2, "100", "10"),
                buy(3, "100", "10"),
                buy(4, "100", "10"),
                buy(5, "100", "10"),
                cancel(1),
                Advance(400),
                buy(6, "100", "10"),
            ],
        ),
    ]
}

fn stops() -> Vec<Scenario> {
    use Step::Connect;
    vec![
        sc(
            "stop without the cap",
            no_stops,
            vec![
                Connect,
                held(
                    1,
                    OrderKind::Stop {
                        trigger: Px::lit("95"),
                        on: Basis::Last,
                        then: Then::Within(Px::lit("0.5")),
                    },
                ),
                held(
                    2,
                    OrderKind::Stop {
                        trigger: Px::lit("95"),
                        on: Basis::Mark,
                        then: Then::Market,
                    },
                ),
            ],
        ),
        sc(
            "trail without the cap",
            no_trails,
            vec![
                Connect,
                held(
                    1,
                    OrderKind::Trail {
                        gap: Gap::Fraction(Fixed::lit("0.05")),
                        step: Px::lit("0"),
                        on: Basis::Last,
                        then: Then::Within(Px::lit("0.5")),
                    },
                ),
                held(
                    2,
                    OrderKind::Trail {
                        gap: Gap::Amount(Px::lit("5")),
                        step: Px::lit("1"),
                        on: Basis::Index,
                        then: Then::Market,
                    },
                ),
            ],
        ),
    ]
}

fn sessions() -> Vec<Scenario> {
    use Step::{
        Advance, CancelOnDisconnect, Connect, Disconnect, Fill, Foreign, Forget, Mute, Restart,
    };
    vec![
        sc(
            "restart adopts our orders",
            any,
            vec![
                Connect,
                buy(1, "100", "20"),
                sell(2, "101", "10"),
                Fill(1, "100", "10"),
                Restart,
                Connect,
                Fill(2, "101", "10"),
                cancel(1),
            ],
        ),
        sc(
            "foreign order",
            any,
            vec![Connect, Foreign(Side::Buy, "90", "10"), Disconnect, Connect],
        ),
        sc(
            "link down and reconcile",
            any,
            vec![
                Connect,
                sub(Stream::Trades),
                Step::Plan(Plan::Silent),
                buy(1, "100", "10"),
                buy(2, "100", "20"),
                buy(3, "100", "10"),
                Disconnect,
                buy(4, "100", "10"),
                Fill(2, "100", "10"),
                Forget(3),
                Connect,
                Step::Trade("100", "1"),
            ],
        ),
        sc(
            "cancel on disconnect",
            any,
            vec![
                Connect,
                CancelOnDisconnect,
                buy(1, "100", "10"),
                Disconnect,
                Connect,
            ],
        ),
        sc(
            "unparseable frame",
            any,
            vec![
                Connect,
                Step::Plan(Plan::Silent),
                buy(1, "100", "10"),
                Step::Bad(Bad::Unparseable),
                Connect,
            ],
        ),
        sc(
            "precision",
            any,
            vec![Connect, buy(1, "100", "10"), Step::Bad(Bad::Precision)],
        ),
        sc(
            "overfill",
            any,
            vec![Connect, buy(1, "100", "10"), Fill(1, "100", "20")],
        ),
        sc(
            "heartbeat",
            any,
            vec![Connect, Advance(6000), Mute, Advance(11_000)],
        ),
    ]
}

fn market() -> Vec<Scenario> {
    use Step::{BookLost, Connect};
    vec![
        sc(
            "book gap",
            any,
            vec![
                Connect,
                Step::Book(vec![(Side::Buy, "99.5", "100"), (Side::Sell, "100", "50")]),
                sub(BOOK),
                Step::Book(vec![(Side::Buy, "99.5", "0"), (Side::Buy, "99", "70")]),
                BookLost,
                Step::Book(vec![(Side::Sell, "100", "20")]),
                Step::Book(vec![(Side::Sell, "101", "5")]),
            ],
        ),
        sc(
            "keyed unsubscribe",
            any,
            vec![
                Connect,
                sub(Stream::Quotes),
                sub(Stream::Trades),
                unsub(Stream::Trades),
                Step::Trade("100", "1"),
                Step::Quote("99.5", "100"),
            ],
        ),
    ]
}

const SNAPSHOT: Step = Step::Cmd(Command::Snapshot);

fn snapshots() -> Vec<Scenario> {
    use Step::{Connect, Disconnect, Fill, Funds, Mute, Restart};
    vec![
        sc(
            "snapshot",
            any,
            vec![
                Connect,
                SNAPSHOT,
                Funds("BTC", "1.5", "0.002"),
                Funds("USDC", "250", "0"),
                buy(1, "100", "20"),
                Fill(1, "100", "10"),
                Fill(1, "101", "10"),
                SNAPSHOT,
                sell(2, "102", "30"),
                Fill(2, "102", "10"),
                SNAPSHOT,
                Fill(2, "102", "20"),
                SNAPSHOT,
            ],
        ),
        sc(
            "snapshot needs ready",
            any,
            vec![
                SNAPSHOT, Connect, SNAPSHOT, Disconnect, SNAPSHOT, Connect, SNAPSHOT, Restart,
                Connect, SNAPSHOT,
            ],
        ),
        sc(
            "snapshot lost with the link",
            any,
            vec![Connect, Mute, SNAPSHOT, Disconnect, Connect, SNAPSHOT],
        ),
    ]
}

pub fn scenarios() -> Vec<Scenario> {
    let mut v = fills();
    v.extend(modifies());
    v.extend(checks());
    v.extend(stops());
    v.extend(sessions());
    v.extend(market());
    v.extend(snapshots());
    v
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Connect => f.write_str("connect"),
            Step::Disconnect => f.write_str("disconnect"),
            Step::Restart => f.write_str("restart"),
            Step::Mute => f.write_str("venue goes silent"),
            Step::Cmd(c) => write!(f, "{}", Cmd(c)),
            Step::Plan(Plan::Ack) => f.write_str("plan ack"),
            Step::Plan(Plan::Nack { code, text }) => write!(f, "plan nack {code} {text}"),
            Step::Plan(Plan::Silent) => f.write_str("plan silent"),
            Step::Plan(Plan::Lose) => f.write_str("plan lose"),
            Step::Fill(c, px, q) => write!(f, "venue fills c{c} {q} @ {px}"),
            Step::Redeliver => f.write_str("venue redelivers the last fill"),
            Step::VenueCancel(c) => write!(f, "venue cancels c{c}"),
            Step::Expire(c) => write!(f, "venue expires c{c}"),
            Step::Forget(c) => write!(f, "venue closes c{c} silently"),
            Step::Foreign(s, px, q) => write!(f, "foreign {s} {q} @ {px}"),
            Step::CancelOnDisconnect => f.write_str("venue cancels on disconnect"),
            Step::Book(ls) => {
                f.write_str("venue book")?;
                for (s, px, q) in ls {
                    write!(f, " {s} {px}x{q}")?;
                }
                Ok(())
            }
            Step::BookLost => f.write_str("venue book update lost"),
            Step::Trade(px, q) => write!(f, "venue trade {q} @ {px}"),
            Step::Quote(b, a) => write!(f, "venue quote {b} / {a}"),
            Step::Bad(b) => write!(f, "venue sends {b:?}"),
            Step::Advance(ms) => write!(f, "advance {ms}ms"),
            Step::Funds(a, c, u) => write!(f, "venue funds {a} cash {c} unsettled {u}"),
        }
    }
}

struct Cmd<'a>(&'a Command);

fn num(x: Fixed<9>) -> String {
    let s = x.to_string();
    let s = s.trim_end_matches('0');
    s.strip_suffix('.').unwrap_or(s).to_owned()
}

fn stream(s: Stream) -> &'static str {
    match s {
        Stream::Quotes => "quotes",
        Stream::Trades => "trades",
        Stream::Book { .. } => "book",
    }
}

fn basis(b: Basis) -> &'static str {
    match b {
        Basis::Last => "",
        Basis::Mark => " on mark",
        Basis::Index => " on index",
    }
}

fn then(t: Then) -> String {
    match t {
        Then::Market => "then market".to_owned(),
        Then::Within(d) => format!("then within {}", num(d)),
    }
}

fn gap(g: Gap) -> String {
    match g {
        Gap::Amount(a) => num(a),
        Gap::Fraction(f) => format!("{} %", num(f * 100)),
    }
}

fn kind(k: OrderKind) -> String {
    match k {
        OrderKind::Limit(px) => num(px),
        OrderKind::Market => "market".to_owned(),
        OrderKind::Stop {
            trigger,
            on,
            then: t,
        } => format!("stop {}{} {}", num(trigger), basis(on), then(t)),
        OrderKind::Trail {
            gap: g,
            step,
            on,
            then: t,
        } => format!(
            "trail {} step {}{} {}",
            gap(g),
            num(step),
            basis(on),
            then(t)
        ),
    }
}

impl fmt::Display for Cmd<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Command::Submit(o) => {
                write!(
                    f,
                    "submit {} {} {} {}",
                    o.coid,
                    o.side,
                    o.instrument,
                    num(o.qty)
                )?;
                match o.kind {
                    OrderKind::Limit(px) => write!(f, " @ {}", num(px))?,
                    k @ (OrderKind::Market | OrderKind::Stop { .. } | OrderKind::Trail { .. }) => {
                        write!(f, " {}", kind(k))?;
                    }
                }
                if o.tif != Tif::Gtc {
                    write!(f, " {:?}", o.tif)?;
                }
                if o.post_only {
                    f.write_str(" post-only")?;
                }
                Ok(())
            }
            Command::Amend { coid, px, qty } => {
                write!(f, "amend {coid}")?;
                if let Some(p) = px {
                    write!(f, " px {}", num(*p))?;
                }
                if let Some(q) = qty {
                    write!(f, " qty {}", num(*q))?;
                }
                Ok(())
            }
            Command::Cancel { coid } => write!(f, "cancel {coid}"),
            Command::CancelAll { instrument } => match instrument {
                Some(i) => write!(f, "cancel all {i}"),
                None => f.write_str("cancel all"),
            },
            Command::Subscribe(k) => write!(f, "subscribe {} {}", k.instrument, stream(k.stream)),
            Command::Unsubscribe(k) => {
                write!(f, "unsubscribe {} {}", k.instrument, stream(k.stream))
            }
            Command::Snapshot => f.write_str("snapshot"),
        }
    }
}

#[derive(Debug, Default)]
pub struct Names(BTreeMap<(char, Text), usize>, BTreeMap<char, usize>);

impl Names {
    fn get(&mut self, kind: char, t: Text) -> String {
        let n = if let Some(n) = self.0.get(&(kind, t)) {
            *n
        } else {
            let c = self.1.entry(kind).or_default();
            *c += 1;
            self.0.insert((kind, t), *c);
            *c
        };
        format!("{kind}{n}")
    }
}

fn reason(r: &Reject) -> String {
    match r {
        Reject::Venue { code, text } => format!("venue {code} {text}"),
        Reject::Denied(d) => format!("denied {d:?}"),
        Reject::Lost => "lost".to_owned(),
    }
}

fn levels(ls: &[Level]) -> String {
    ls.iter().fold(String::new(), |mut s, l| {
        write!(s, " {} {}x{}", l.side, num(l.px), num(l.qty)).expect("String write");
        s
    })
}

fn account(a: &AccountEvent) -> String {
    match a {
        AccountEvent::Funding {
            id,
            instrument,
            amount,
            asset,
            ..
        } => format!("funding {id} {instrument} {} {asset}", num(*amount)),
        AccountEvent::Settlement {
            id, asset, prices, ..
        } => {
            let mut s = format!("settlement {id} {asset}");
            for (i, p) in prices {
                let _ = write!(s, " {i}@{}", num(*p));
            }
            s
        }
        AccountEvent::Delivery {
            id,
            instrument,
            px,
            fee,
            fee_asset,
            ..
        } => format!(
            "delivery {id} {instrument} @ {} fee {} {fee_asset}",
            num(*px),
            num(*fee)
        ),
        AccountEvent::Transfer {
            id, asset, amount, ..
        } => format!("transfer {id} {} {asset}", num(*amount)),
    }
}

fn side(q: Option<(Px, Qty)>) -> String {
    q.map_or("-".to_owned(), |(p, q)| format!("{}x{}", num(p), num(q)))
}

impl Names {
    pub fn event(&mut self, e: &Event) -> String {
        match e {
            Event::Order(o) => self.order(o),
            Event::Market(m) => self.market(m),
            Event::Session(s) => match s {
                SessionEvent::Up { .. } => "up".to_owned(),
                SessionEvent::Down { why, .. } => format!("down {}", why_text(why)),
                SessionEvent::Syncing { .. } => "syncing".to_owned(),
                SessionEvent::Ready { .. } => "ready".to_owned(),
            },
            Event::Report(r) => self.report(r),
            Event::Instrument(i) => format!(
                "instrument {} {} {} lot {} settle {}",
                i.id,
                match i.value {
                    Value::Linear(k) => format!("linear {}", num(k)),
                    Value::Inverse(k) => format!("inverse {}", num(k)),
                },
                match i.margin {
                    Margin::Premium => "premium",
                    Margin::Variation => "variation",
                },
                num(i.lot),
                i.settle
            ),
            Event::Account(a) => account(a),
        }
    }

    fn voi(&mut self, v: Option<crate::id::VenueOrderId>) -> String {
        v.map_or("-".to_owned(), |v| self.get('v', v.0))
    }

    fn order(&mut self, o: &OrderEvent) -> String {
        match o {
            OrderEvent::Accepted { coid, voi, .. } => {
                format!("accepted {coid} {}", self.voi(*voi))
            }
            OrderEvent::Rejected {
                coid, reason: r, ..
            } => {
                format!("rejected {coid} {}", reason(r))
            }
            OrderEvent::Unknown { coid, .. } => format!("unknown {coid}"),
            OrderEvent::Filled { coid, fill, leaves } => format!(
                "filled {coid} {} {} @ {} leaves {} {:?}",
                self.get('x', fill.exec.0),
                num(fill.qty),
                num(fill.px),
                num(*leaves),
                fill.liquidity
            ),
            OrderEvent::Amended { coid, px, qty, .. } => {
                format!("amended {coid} {} @ {}", num(*qty), num(*px))
            }
            OrderEvent::AmendRejected {
                coid, reason: r, ..
            } => {
                format!("amend-rejected {coid} {}", reason(r))
            }
            OrderEvent::Canceled { coid, .. } => format!("canceled {coid}"),
            OrderEvent::Expired { coid, .. } => format!("expired {coid}"),
            OrderEvent::CancelRejected {
                coid, reason: r, ..
            } => {
                format!("cancel-rejected {coid} {}", reason(r))
            }
            OrderEvent::Triggered { coid, trigger, .. } => {
                format!("triggered {coid} @ {}", num(*trigger))
            }
        }
    }

    fn market(&mut self, m: &MarketEvent) -> String {
        match m {
            MarketEvent::Quote {
                instrument,
                bid,
                ask,
                ..
            } => format!("quote {instrument} {} / {}", side(*bid), side(*ask)),
            MarketEvent::Trade {
                instrument,
                id,
                px,
                qty,
                aggressor,
                ..
            } => format!(
                "trade {instrument} {} {} @ {} {}",
                self.get('t', id.0),
                num(*qty),
                num(*px),
                aggressor.map_or("-".to_owned(), |s| s.to_string())
            ),
            MarketEvent::Book {
                instrument,
                seq,
                snapshot,
                levels: ls,
                ..
            } => format!(
                "book {instrument} seq {seq}{}{}",
                if *snapshot { " snapshot" } else { "" },
                levels(ls)
            ),
            MarketEvent::Gap { key, .. } => {
                format!("gap {} {}", key.instrument, stream(key.stream))
            }
        }
    }

    fn report(&mut self, r: &Report) -> String {
        match r {
            Report::Adopted(o) | Report::Foreign(o) => format!(
                "{} {} {} {} {} @ {} filled {}",
                if matches!(r, Report::Adopted(_)) {
                    "adopted"
                } else {
                    "foreign"
                },
                o.coid.map_or("-".to_owned(), |c| c.to_string()),
                self.get('v', o.voi.0),
                o.side,
                num(o.qty),
                kind(o.kind),
                num(o.filled)
            ),
            Report::ForeignFill(f) => format!(
                "foreign-fill {} {} {} @ {}",
                self.voi(f.voi),
                self.get('x', f.exec.0),
                num(f.qty),
                num(f.px)
            ),
            Report::FillGap { coid, venue, ours } => {
                format!("fill-gap {coid} venue {} ours {}", num(*venue), num(*ours))
            }
            Report::Snapshot(x) => {
                let mut s = format!("snapshot {}", x.id);
                for p in &x.positions {
                    let _ = write!(s, " {} {} @ {}", p.instrument, num(p.qty), num(p.avg_px));
                }
                for b in &x.balances {
                    let _ = write!(
                        s,
                        " {} cash {} unsettled {}",
                        b.asset,
                        num(b.cash),
                        num(b.unsettled)
                    );
                }
                s
            }
        }
    }
}

fn why_text(w: &Why) -> String {
    match w {
        Why::Link(_) => "link".to_owned(),
        other => other.to_string(),
    }
}

#[derive(Clone, Copy, Debug)]
struct Track {
    qty: Qty,
    accepted: bool,
    done: bool,
    held: bool,
    filled: Qty,
}

#[derive(Default)]
struct Check {
    orders: BTreeMap<ClientOrderId, Track>,
    execs: BTreeSet<ExecId>,
    snapshot: Option<u64>,
}

impl Check {
    fn command(&mut self, c: &Command) {
        if let Command::Submit(o) = c {
            self.orders.entry(o.coid).or_insert(Track {
                qty: o.qty,
                accepted: false,
                done: false,
                held: o.kind.held(),
                filled: Qty::default(),
            });
        }
    }

    fn event(&mut self, e: &Event) -> Result<(), String> {
        match e {
            Event::Order(o) => self.order(o),
            Event::Report(Report::Adopted(o)) => {
                let c = o.coid.ok_or("adopted without coid")?;
                self.orders.insert(
                    c,
                    Track {
                        qty: o.qty,
                        accepted: true,
                        done: false,
                        held: o.kind.held(),
                        filled: o.filled,
                    },
                );
                Ok(())
            }
            Event::Report(Report::Snapshot(x)) => {
                if self.snapshot.is_some_and(|l| x.id <= l) {
                    return Err(format!("snapshot id {} after {:?}", x.id, self.snapshot));
                }
                self.snapshot = Some(x.id);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn order(&mut self, o: &OrderEvent) -> Result<(), String> {
        let coid = match o {
            OrderEvent::Rejected {
                reason: Reject::Denied(Deny::Duplicate),
                ..
            }
            | OrderEvent::AmendRejected { .. }
            | OrderEvent::CancelRejected { .. } => return Ok(()),
            OrderEvent::Accepted { coid, .. }
            | OrderEvent::Rejected { coid, .. }
            | OrderEvent::Unknown { coid, .. }
            | OrderEvent::Filled { coid, .. }
            | OrderEvent::Amended { coid, .. }
            | OrderEvent::Canceled { coid, .. }
            | OrderEvent::Expired { coid, .. }
            | OrderEvent::Triggered { coid, .. } => *coid,
        };
        let t = self
            .orders
            .get_mut(&coid)
            .ok_or_else(|| format!("{coid}: event for an order never submitted"))?;
        let bad = |m: &str| Err(format!("{coid}: {m}"));
        match o {
            OrderEvent::Accepted { .. } if t.accepted => return bad("accepted twice"),
            OrderEvent::Accepted { .. } if t.done => return bad("accepted after done"),
            OrderEvent::Accepted { .. } => t.accepted = true,
            OrderEvent::Rejected { .. } if t.accepted || t.done => {
                return bad("rejected after accepted or done");
            }
            OrderEvent::Rejected { .. } => t.done = true,
            OrderEvent::Unknown { .. } if t.accepted || t.done => {
                return bad("unknown after accepted or done");
            }
            OrderEvent::Filled { fill, leaves, .. } => {
                if !t.accepted {
                    return bad("filled before accepted");
                }
                if !self.execs.insert(fill.exec) {
                    return bad("exec id twice");
                }
                t.filled += fill.qty;
                if t.filled > t.qty {
                    return bad("overfilled");
                }
                if *leaves != t.qty - t.filled {
                    return bad("leaves disagree with fills");
                }
                if leaves.is_zero() {
                    t.done = true;
                }
            }
            OrderEvent::Amended { qty, .. } => {
                if !t.accepted || t.done {
                    return bad("amended while not working");
                }
                t.qty = *qty;
            }
            OrderEvent::Canceled { .. } | OrderEvent::Expired { .. } => {
                if !t.accepted || t.done {
                    return bad("closed while not working");
                }
                t.done = true;
            }
            OrderEvent::Triggered { .. } => {
                if !t.accepted || t.done || !t.held {
                    return bad("triggered while not held");
                }
                t.held = false;
            }
            OrderEvent::Unknown { .. }
            | OrderEvent::AmendRejected { .. }
            | OrderEvent::CancelRejected { .. } => {}
        }
        Ok(())
    }
}

struct Run<'f, F: Fixture> {
    f: &'f F,
    s: Settings,
    ex: Exchange,
    sim: F::S,
    adapter: F::A,
    now: Time,
    connected: bool,
    muted: bool,
    out: Out,
    wire: Frames,
    replies: VecDeque<(u64, Answer)>,
    notes: Vec<Note>,
    names: Names,
    check: Check,
    log: String,
    journal: Vec<u8>,
    trace: String,
}

fn label(s: &Settings, sep: Sep, coid: u64) -> Target {
    let mut l = String::new();
    s.tag.label(sep, ClientOrderId(coid), &mut l);
    Target::Label(l)
}

fn trace_frame(t: &mut String, chan: Chan, f: Frame<'_>) {
    match f {
        Frame::Text(s) => writeln!(t, "frame {chan} {s}"),
        Frame::Binary(b) => writeln!(t, "frame {chan} {b:?}"),
    }
    .expect("String write");
}

fn trace_request(t: &mut String, r: &Request) {
    writeln!(
        t,
        "request {} {} {} {}",
        r.id,
        r.method.as_str(),
        r.target,
        String::from_utf8_lossy(&r.body)
    )
    .expect("String write");
}

impl<'f, F: Fixture> Run<'f, F> {
    fn new(f: &'f F) -> Run<'f, F> {
        let s = settings();
        let ins = instruments();
        Run {
            f,
            s,
            ex: Exchange::new(ins.clone()),
            sim: f.sim(&s),
            adapter: f.adapter(&s, &ins),
            now: Time::from_unix_ns(1_800_000_000_000_000_000),
            connected: false,
            muted: false,
            out: Out::default(),
            wire: Frames::default(),
            replies: VecDeque::new(),
            notes: Vec::new(),
            names: Names::default(),
            check: Check::default(),
            log: String::new(),
            journal: Vec::new(),
            trace: String::new(),
        }
    }

    fn input(&mut self, i: &InputRef<'_>) {
        bin_prot::frame::write(i, &mut self.journal);
        self.adapter.input(i, &mut self.out);
        self.drain();
    }

    fn drain(&mut self) {
        for e in mem::take(&mut self.out.events) {
            writeln!(self.trace, "{e:?}").expect("String write");
            let line = self.names.event(&e);
            writeln!(self.log, "  {line}").expect("String write");
            if let Err(m) = self.check.event(&e) {
                panic!("invariant: {m}\n{}", self.log);
            }
        }
        let live = self.connected && !self.muted;
        for (chan, f) in self.out.frames.iter() {
            trace_frame(&mut self.trace, chan, f);
            if live {
                self.sim
                    .frame(&mut self.ex, self.now, chan, f, &mut self.wire);
            }
        }
        self.out.frames.clear();
        for r in mem::take(&mut self.out.requests) {
            trace_request(&mut self.trace, &r);
            let a = self.sim.request(&mut self.ex, self.now, &r);
            self.replies.push_back((r.id, a));
        }
        let first = self.out.close.drain(..).next();
        if let Some(Close::Chan(_, why) | Close::All(why)) = first {
            self.down(&why.to_string());
        }
    }

    fn down(&mut self, why: &str) {
        if !self.connected {
            return;
        }
        self.connected = false;
        self.muted = false;
        self.ex.disconnect();
        self.wire.clear();
        let at = self.now;
        for chan in self.adapter.channels().to_vec() {
            self.input(&InputRef::Link {
                at,
                chan,
                link: Link::Down {
                    why: why.to_owned(),
                },
            });
        }
    }

    fn pump(&mut self) {
        for _ in 0..10_000 {
            self.ex.take_notes(&mut self.notes);
            if self.connected && !self.muted {
                for n in mem::take(&mut self.notes) {
                    self.sim.note(&self.ex, self.now, &n, &mut self.wire);
                }
            }
            self.notes.clear();
            if self.wire.is_empty() && self.replies.is_empty() {
                return;
            }
            while let Some((id, a)) = self.replies.pop_front() {
                let at = self.now;
                self.input(&InputRef::Reply {
                    at,
                    id,
                    reply: a.reply(),
                });
            }
            let batch = mem::take(&mut self.wire);
            for (chan, frame) in batch.iter() {
                if !self.connected {
                    break;
                }
                let at = self.now;
                self.input(&InputRef::Frame { at, chan, frame });
            }
        }
        panic!("frames never settle\n{}", self.log);
    }

    fn advance(&mut self, ms: i64) {
        let to = self.now + Span::milliseconds(ms);
        let mut last = None;
        while let Some(d) = self.adapter.deadline().filter(|&d| d <= to) {
            assert!(last != Some(d), "deadline does not move\n{}", self.log);
            last = Some(d);
            self.now = self.now.max(d);
            let at = self.now;
            self.input(&InputRef::Tick { at });
            self.pump();
        }
        self.now = to;
    }

    fn step(&mut self, st: &Step) {
        writeln!(self.log, "> {st}").expect("String write");
        let s = self.s;
        let sep = self.adapter.caps().sep;
        match st {
            Step::Connect => {
                self.connected = true;
                self.sim.link_up(&mut self.ex);
                let at = self.now;
                for chan in self.adapter.channels().to_vec() {
                    self.input(&InputRef::Link {
                        at,
                        chan,
                        link: Link::Up,
                    });
                }
            }
            Step::Disconnect => self.down("closed by peer"),
            Step::Restart => {
                self.verify_replay();
                self.connected = false;
                self.muted = false;
                self.ex.disconnect();
                self.adapter = self.f.adapter(&s, self.ex.instruments());
                self.sim = self.f.sim(&s);
                self.check.snapshot = None;
            }
            Step::Mute => self.muted = true,
            Step::Cmd(c) => {
                self.check.command(c);
                let at = self.now;
                self.input(&InputRef::Command { at, cmd: *c });
            }
            Step::Plan(p) => self.ex.plan(*p),
            Step::Fill(c, px, q) => {
                self.ex.fill(
                    &label(&s, sep, *c),
                    Px::lit(px),
                    Qty::lit(q),
                    Liquidity::Maker,
                );
            }
            Step::Redeliver => self.ex.redeliver_last_fill(),
            Step::VenueCancel(c) => {
                self.ex.close(&label(&s, sep, *c), false, true);
            }
            Step::Expire(c) => {
                self.ex.close(&label(&s, sep, *c), true, true);
            }
            Step::Forget(c) => {
                self.ex.close(&label(&s, sep, *c), false, false);
            }
            Step::Foreign(sd, px, q) => {
                self.ex.place_foreign(perp(), *sd, Px::lit(px), Qty::lit(q));
            }
            Step::CancelOnDisconnect => self.ex.cancel_on_disconnect = true,
            Step::Book(ls) => {
                let ls = ls
                    .iter()
                    .map(|(sd, px, q)| Level {
                        side: *sd,
                        px: Px::lit(px),
                        qty: Qty::lit(q),
                    })
                    .collect();
                self.ex.book(perp(), ls, true);
            }
            Step::BookLost => {
                let l = Level {
                    side: Side::Buy,
                    px: Px::lit("98"),
                    qty: Qty::lit("10"),
                };
                self.ex.book(perp(), vec![l], false);
            }
            Step::Trade(px, q) => self.ex.trade(perp(), Px::lit(px), Qty::lit(q), Side::Buy),
            Step::Quote(b, a) => self.ex.quote(
                perp(),
                Some((Px::lit(b), Qty::lit("10"))),
                Some((Px::lit(a), Qty::lit("10"))),
            ),
            Step::Bad(b) => {
                if self.connected {
                    self.sim.bad(&self.ex, *b, &mut self.wire);
                }
            }
            Step::Advance(ms) => self.advance(*ms),
            Step::Funds(a, c, u) => self.ex.set_funds(Funds {
                asset: sym(a),
                cash: Fixed::lit(c),
                unsettled: Fixed::lit(u),
            }),
        }
        self.pump();
    }

    fn verify_replay(&mut self) {
        let mut a = self.f.adapter(&self.s, self.ex.instruments());
        let mut out = Out::default();
        let mut trace = String::new();
        let mut rest = &self.journal[..];
        while !rest.is_empty() {
            let (head, body) = rest.split_at(bin_prot::frame::HEADER);
            let n = usize::try_from(u64::from_le_bytes(head.try_into().expect("header")))
                .expect("frame fits");
            let (one, tail) = body.split_at(n);
            rest = tail;
            let i: InputRef<'_> = bin_prot::from_slice(one).expect("journal record");
            a.input(&i, &mut out);
            for e in out.events.drain(..) {
                writeln!(trace, "{e:?}").expect("String write");
            }
            for (chan, f) in out.frames.iter() {
                trace_frame(&mut trace, chan, f);
            }
            for r in &out.requests {
                trace_request(&mut trace, r);
            }
            out.clear();
        }
        assert!(
            trace == self.trace,
            "replay differs from the live run\nlive:\n{}\nreplay:\n{trace}",
            self.trace
        );
        self.journal.clear();
        self.trace.clear();
    }
}

pub fn run<F: Fixture>(f: &F, sc: &Scenario) -> String {
    let mut r = Run::new(f);
    for st in &sc.steps {
        r.step(st);
    }
    r.verify_replay();
    r.log
}

fn diff(want: &str, got: &str) -> String {
    let (want, got): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    let mut s = String::new();
    for i in 0..want.len().max(got.len()) {
        let (a, b) = (want.get(i).copied(), got.get(i).copied());
        if a != b {
            writeln!(
                s,
                "line {}:\n  want: {}\n  got:  {}",
                i + 1,
                a.unwrap_or("<none>"),
                b.unwrap_or("<none>")
            )
            .expect("String write");
            break;
        }
    }
    s
}

pub fn run_all<F: Fixture>(f: &F, caps: Caps) {
    let mut failed = String::new();
    for sc in scenarios().iter().filter(|sc| (sc.needs)(caps)) {
        let a = run(f, sc);
        let b = run(f, sc);
        if a != b {
            writeln!(
                failed,
                "== {}: not deterministic\n{}",
                sc.name,
                diff(&a, &b)
            )
            .expect("String write");
        } else if a != sc.expect {
            writeln!(failed, "== {}\n{}\n{a}", sc.name, diff(sc.expect, &a)).expect("String write");
        }
    }
    assert!(failed.is_empty(), "\n{failed}");
}

const EXPECT: &[(&str, &str)] = &[
    (
        "ack",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
",
    ),
    (
        "nack",
        "\
> connect
  up
  syncing
  ready
> plan nack 10009 not_enough_funds
> submit c1 buy BTC-PERP 10 @ 100
  rejected c1 venue 10009 not_enough_funds
",
    ),
    (
        "fill before ack",
        "\
> connect
  up
  syncing
  ready
> plan silent
> submit c1 buy BTC-PERP 10 @ 100
> venue fills c1 10 @ 100
  accepted c1 v1
  filled c1 x1 10 @ 100 leaves 0 Maker
> advance 3000ms
",
    ),
    (
        "duplicate fill",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 20 @ 100
  accepted c1 v1
> venue fills c1 10 @ 100
  filled c1 x1 10 @ 100 leaves 10 Maker
> venue redelivers the last fill
",
    ),
    (
        "partial fills",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 30 @ 100
  accepted c1 v1
> venue fills c1 10 @ 100
  filled c1 x1 10 @ 100 leaves 20 Maker
> venue fills c1 20 @ 99.5
  filled c1 x2 20 @ 99.5 leaves 0 Maker
",
    ),
    (
        "fill after cancel",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 20 @ 100
  accepted c1 v1
> cancel c1
  canceled c1
> venue fills c1 10 @ 100
  filled c1 x1 10 @ 100 leaves 10 Maker
",
    ),
    (
        "amend",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 20 @ 100
  accepted c1 v1
> amend c1 px 100.5
  amended c1 20 @ 100.5
> amend c1 qty 30
  amended c1 30 @ 100.5
> plan nack 10041 price_too_far
> amend c1 px 120
  amend-rejected c1 venue 10041 price_too_far
> amend c1 px 100.5
  amend-rejected c1 denied NoChange
> amend c1 px 100.25
  amend-rejected c1 denied BadPx
> venue fills c1 10 @ 100.5
  filled c1 x1 10 @ 100.5 leaves 20 Maker
> amend c1 qty 10
  amend-rejected c1 denied BadQty
",
    ),
    (
        "cancel too late",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> submit c2 buy BTC-PERP 10 @ 100
  accepted c2 v2
> venue fills c1 10 @ 100
  filled c1 x1 10 @ 100 leaves 0 Maker
> cancel c1
  cancel-rejected c1 denied NotLive
> plan nack 11044 not_open_order
> cancel c2
  cancel-rejected c2 venue 11044 not_open_order
> cancel c9
  cancel-rejected c9 denied UnknownOrder
",
    ),
    (
        "silent venue, order found",
        "\
> connect
  up
  syncing
  ready
> plan silent
> submit c1 buy BTC-PERP 10 @ 100
> advance 3000ms
  unknown c1
  syncing
  accepted c1 v1
  ready
",
    ),
    (
        "silent venue, order lost",
        "\
> connect
  up
  syncing
  ready
> plan lose
> submit c1 buy BTC-PERP 10 @ 100
> submit c2 buy BTC-PERP 10 @ 100
  accepted c2 v1
> advance 3000ms
  unknown c1
  syncing
  rejected c1 lost
  ready
",
    ),
    (
        "denied before the wire",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> submit c1 buy BTC-PERP 10 @ 100
  rejected c1 denied Duplicate
> submit c2 buy BTC-PERP 10 @ 100.3
  rejected c2 denied BadPx
> submit c3 buy BTC-PERP 15 @ 100
  rejected c3 denied BadQty
> submit c4 buy BTC-PERP 0 @ 100
  rejected c4 denied BadQty
> submit c5 buy ETH-PERP 10 @ 100
  rejected c5 denied UnknownInstrument
> submit c6 buy BTC-PERP 10 market post-only
  rejected c6 denied BadPx
",
    ),
    (
        "stop without the cap",
        "\
> connect
  up
  syncing
  ready
> submit c1 sell BTC-PERP 10 stop 95 then within 0.5
  rejected c1 denied Unsupported
> submit c2 sell BTC-PERP 10 stop 95 on mark then market
  rejected c2 denied Unsupported
",
    ),
    (
        "trail without the cap",
        "\
> connect
  up
  syncing
  ready
> submit c1 sell BTC-PERP 10 trail 5 % step 0 then within 0.5
  rejected c1 denied Unsupported
> submit c2 sell BTC-PERP 10 trail 5 step 1 on index then market
  rejected c2 denied Unsupported
",
    ),
    (
        "budget",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> submit c2 buy BTC-PERP 10 @ 100
  accepted c2 v2
> submit c3 buy BTC-PERP 10 @ 100
  accepted c3 v3
> submit c4 buy BTC-PERP 10 @ 100
  accepted c4 v4
> submit c5 buy BTC-PERP 10 @ 100
  rejected c5 denied Budget
> cancel c1
  canceled c1
> advance 400ms
> submit c6 buy BTC-PERP 10 @ 100
  accepted c6 v5
",
    ),
    (
        "venue cancel and expiry",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> submit c2 buy BTC-PERP 10 @ 100
  accepted c2 v2
> venue cancels c1
  canceled c1
> venue expires c2
  expired c2
",
    ),
    (
        "ioc expires",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100 Ioc
  accepted c1 v1
  expired c1
",
    ),
    (
        "cancel all",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> submit c2 buy BTC-PERP 10 @ 99
  accepted c2 v2
> cancel all
  canceled c1
  canceled c2
",
    ),
    (
        "restart adopts our orders",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 20 @ 100
  accepted c1 v1
> submit c2 sell BTC-PERP 10 @ 101
  accepted c2 v2
> venue fills c1 10 @ 100
  filled c1 x1 10 @ 100 leaves 10 Maker
> restart
> connect
  up
  syncing
  adopted c1 v1 buy 20 @ 100 filled 10
  adopted c2 v2 sell 10 @ 101 filled 0
  ready
> venue fills c2 10 @ 101
  filled c2 x2 10 @ 101 leaves 0 Maker
> cancel c1
  canceled c1
",
    ),
    (
        "foreign order",
        "\
> connect
  up
  syncing
  ready
> foreign buy 10 @ 90
> disconnect
  down link
> connect
  up
  syncing
  foreign - v1 buy 10 @ 90 filled 0
  ready
",
    ),
    (
        "link down and reconcile",
        "\
> connect
  up
  syncing
  ready
> subscribe BTC-PERP trades
> plan silent
> submit c1 buy BTC-PERP 10 @ 100
> submit c2 buy BTC-PERP 20 @ 100
  accepted c2 v1
> submit c3 buy BTC-PERP 10 @ 100
  accepted c3 v2
> disconnect
  unknown c1
  down link
> submit c4 buy BTC-PERP 10 @ 100
  rejected c4 denied NotReady
> venue fills c2 10 @ 100
> venue closes c3 silently
> connect
  up
  syncing
  filled c2 x1 10 @ 100 leaves 10 Maker
  accepted c1 v3
  canceled c3
  ready
> venue trade 1 @ 100
  trade BTC-PERP t1 1 @ 100 buy
",
    ),
    (
        "cancel on disconnect",
        "\
> connect
  up
  syncing
  ready
> venue cancels on disconnect
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> disconnect
  down link
> connect
  up
  syncing
  canceled c1
  ready
",
    ),
    (
        "unparseable frame",
        "\
> connect
  up
  syncing
  ready
> plan silent
> submit c1 buy BTC-PERP 10 @ 100
> venue sends Unparseable
  unknown c1
  down fault: unparseable frame
> connect
  up
  syncing
  accepted c1 v1
  ready
",
    ),
    (
        "precision",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> venue sends Precision
  down fault: more decimals than Fixed<9>
",
    ),
    (
        "overfill",
        "\
> connect
  up
  syncing
  ready
> submit c1 buy BTC-PERP 10 @ 100
  accepted c1 v1
> venue fills c1 20 @ 100
  down fault: overfill c1
",
    ),
    (
        "heartbeat",
        "\
> connect
  up
  syncing
  ready
> advance 6000ms
> venue goes silent
> advance 11000ms
  down heartbeat
",
    ),
    (
        "book gap",
        "\
> connect
  up
  syncing
  ready
> venue book buy 99.5x100 sell 100x50
> subscribe BTC-PERP book
  book BTC-PERP seq 1 snapshot buy 99.5x100 sell 100x50
> venue book buy 99.5x0 buy 99x70
  book BTC-PERP seq 2 buy 99.5x0 buy 99x70
> venue book update lost
> venue book sell 100x20
  gap BTC-PERP book
  book BTC-PERP seq 4 snapshot buy 98x10 buy 99x70 sell 100x20
> venue book sell 101x5
  book BTC-PERP seq 5 sell 101x5
",
    ),
    (
        "keyed unsubscribe",
        "\
> connect
  up
  syncing
  ready
> subscribe BTC-PERP quotes
> subscribe BTC-PERP trades
> unsubscribe BTC-PERP trades
> venue trade 1 @ 100
> venue quote 99.5 / 100
  quote BTC-PERP 99.5x10 / 100x10
",
    ),
    (
        "snapshot",
        "\
> connect
  up
  syncing
  ready
> snapshot
  snapshot 1
> venue funds BTC cash 1.5 unsettled 0.002
> venue funds USDC cash 250 unsettled 0
> submit c1 buy BTC-PERP 20 @ 100
  accepted c1 v1
> venue fills c1 10 @ 100
  filled c1 x1 10 @ 100 leaves 10 Maker
> venue fills c1 10 @ 101
  filled c1 x2 10 @ 101 leaves 0 Maker
> snapshot
  snapshot 2 BTC-PERP 20 @ 100.5 BTC cash 1.5 unsettled 0.002 USDC cash 250 unsettled 0
> submit c2 sell BTC-PERP 30 @ 102
  accepted c2 v2
> venue fills c2 10 @ 102
  filled c2 x3 10 @ 102 leaves 20 Maker
> snapshot
  snapshot 3 BTC-PERP 10 @ 100.5 BTC cash 1.5 unsettled 0.002 USDC cash 250 unsettled 0
> venue fills c2 20 @ 102
  filled c2 x4 20 @ 102 leaves 0 Maker
> snapshot
  snapshot 4 BTC-PERP -10 @ 102 BTC cash 1.5 unsettled 0.002 USDC cash 250 unsettled 0
",
    ),
    (
        "snapshot needs ready",
        "\
> snapshot
> connect
  up
  syncing
  ready
> snapshot
  snapshot 1
> disconnect
  down link
> snapshot
> connect
  up
  syncing
  ready
> snapshot
  snapshot 2
> restart
> connect
  up
  syncing
  ready
> snapshot
  snapshot 1
",
    ),
    (
        "snapshot lost with the link",
        "\
> connect
  up
  syncing
  ready
> venue goes silent
> snapshot
> disconnect
  down link
> connect
  up
  syncing
  ready
> snapshot
  snapshot 1
",
    ),
];
