use fixed::Fixed;
use time_ns::{Span, Time};
use venue::book::{Seq, Sequencer};
use venue::budget::{Budget, Class};
use venue::orders::{Fact, Gate, Orders, State};
use venue::session::Session;
use venue::{
    Address, Amend, Caps, Chan, ClientOrderId, Close, Command, Event, ExecId, Fault, Fill, Flags,
    Frame, InputRef, Instrument, InstrumentId, InstrumentKind, Kinds, Link, Liquidity, Margin,
    Open, Order, OrderEvent, OrderKind, Out, Px, Qty, Reply, Report, Sep, Side, Stream, SubKey,
    Symbol, Tag, Text, Tif, Ts, Value, VenueId, VenueOrderId, Why,
};

const T0: Time = Time::from_unix_ns(1_800_000_000_000_000_000);

fn ms(n: i64) -> Time {
    T0 + Span::milliseconds(n)
}

fn sym(s: &str) -> Symbol {
    Symbol::new(s).expect("symbol")
}

fn perp() -> InstrumentId {
    InstrumentId {
        venue: VenueId(1),
        symbol: sym("BTC-PERP"),
    }
}

fn instrument() -> Instrument {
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
    }
}

const CAPS: Caps = Caps {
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
    address: Address::VenueIdOnly,
    cancel_all: true,
    sep: Sep::Dot,
};

fn order(coid: u64, qty: &str) -> Order {
    Order {
        coid: ClientOrderId(coid),
        instrument: perp(),
        side: Side::Buy,
        qty: Qty::lit(qty),
        kind: OrderKind::Limit(Px::lit("100")),
        tif: Tif::Gtc,
        post_only: false,
        reduce_only: false,
    }
}

fn voi(s: &str) -> VenueOrderId {
    VenueOrderId::new(s).expect("voi")
}

fn fill(v: &str, exec: &str, qty: &str) -> Fill {
    Fill {
        instrument: perp(),
        side: Side::Buy,
        voi: Some(voi(v)),
        exec: ExecId::new(exec).expect("exec"),
        px: Px::lit("100"),
        qty: Qty::lit(qty),
        fee: Fixed::default(),
        fee_asset: sym("BTC"),
        liquidity: Liquidity::Maker,
        ts: Ts::local(T0),
    }
}

struct Book {
    orders: Orders,
    budget: Budget,
    inst: Instrument,
    out: Out,
}

impl Book {
    fn new() -> Book {
        Book {
            orders: Orders::new(Span::seconds(2)),
            budget: Budget::unlimited(),
            inst: instrument(),
            out: Out::default(),
        }
    }

    fn submit(&mut self, o: Order) -> bool {
        let mut g = Gate {
            caps: CAPS,
            instrument: Some(&self.inst),
            ready: true,
            budget: &mut self.budget,
        };
        self.orders.submit(T0, o, &mut g, &mut self.out)
    }

    fn ack(&mut self, coid: u64, v: &str) {
        let f = Fact::Ack {
            coid: ClientOrderId(coid),
            voi: voi(v),
            venue_ts: None,
        };
        self.orders.apply(f, T0, &mut self.out);
    }

    fn take(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.out.events)
    }
}

#[test]
fn tag_labels() {
    let t = Tag::new("qm1").expect("tag");
    let mut s = String::new();
    t.label(Sep::Dot, ClientOrderId(42), &mut s);
    assert_eq!(s, "qm1.42");
    s.clear();
    t.label(Sep::Dash, ClientOrderId(42), &mut s);
    assert_eq!(s, "qm1-42");
    assert_eq!(t.parse(Sep::Dot, "qm1.42"), Some(ClientOrderId(42)));
    assert_eq!(t.parse(Sep::Dash, "qm1-42"), Some(ClientOrderId(42)));
    assert_eq!(t.parse(Sep::Dot, "qm1.0"), Some(ClientOrderId(0)));
    assert_eq!(t.parse(Sep::Dash, "qm1.42"), None);
    assert_eq!(t.parse(Sep::Dot, "qm1-42"), None);
    for bad in [
        "qm1.042",
        "qm1.",
        "qm1.4a",
        "qm2.4",
        "qm1",
        "qm1.+4",
        "qm1.18446744073709551616",
    ] {
        assert_eq!(t.parse(Sep::Dot, bad), None, "{bad}");
    }
    for bad in ["", "QM", "q.m", "abcdefghi"] {
        assert!(Tag::new(bad).is_none(), "{bad}");
    }
}

#[test]
fn text() {
    let max = "a".repeat(31);
    assert_eq!(Text::new(&max).map(|t| t.as_str().len()), Some(31));
    assert!(Text::new(&"a".repeat(32)).is_none());
    assert!(Text::new("ab") < Text::new("b"));
    let t = Text::new("BTC-PERP").expect("text");
    assert_eq!(bin_prot::from_slice::<Text>(&bin_prot::to_vec(&t)), Ok(t));
    assert!(bin_prot::from_slice::<Text>(&bin_prot::to_vec("a".repeat(32).as_str())).is_err());
}

#[test]
fn budget_keeps_cancels() {
    let mut b = Budget::new(3, Span::milliseconds(100), 1);
    assert!(b.take(T0, Class::Order));
    assert!(b.take(T0, Class::Order));
    assert!(!b.take(T0, Class::Order));
    assert!(b.take(T0, Class::Cancel));
    assert!(!b.take(T0, Class::Cancel));
    assert!(b.take(ms(100), Class::Cancel));
    assert!(!b.take(ms(150), Class::Order));
    assert!(b.take(ms(300), Class::Order));
    assert_eq!(b.tokens(ms(10_000)), 3);
    assert_eq!(b.tokens(ms(5_000)), 3);
}

#[test]
fn sequencer() {
    let k = SubKey {
        instrument: perp(),
        stream: Stream::Book { depth: 10 },
    };
    let mut s = Sequencer::default();
    assert_eq!(s.delta(k, 0, 1), Seq::Syncing);
    s.reset(k);
    assert_eq!(s.delta(k, 0, 1), Seq::Syncing);
    s.snapshot(k, 10);
    assert_eq!(s.delta(k, 9, 10), Seq::Stale);
    assert_eq!(s.delta(k, 10, 11), Seq::InOrder);
    assert_eq!(s.delta(k, 12, 13), Seq::Gap);
    assert_eq!(s.delta(k, 13, 14), Seq::Syncing);
    s.snapshot(k, 20);
    assert_eq!(s.delta(k, 20, 21), Seq::InOrder);
}

#[test]
fn input_round_trip() {
    let inputs = [
        InputRef::Command {
            at: T0,
            cmd: Command::Submit(order(7, "10")),
        },
        InputRef::Command {
            at: T0,
            cmd: Command::Snapshot,
        },
        InputRef::Frame {
            at: ms(1),
            chan: Chan(0),
            frame: Frame::Text("{\"id\":1}"),
        },
        InputRef::Frame {
            at: ms(2),
            chan: Chan(2),
            frame: Frame::Binary(&[0, 255, 7]),
        },
        InputRef::Link {
            at: ms(3),
            chan: Chan(1),
            link: Link::Down {
                why: "reset".to_owned(),
            },
        },
        InputRef::Link {
            at: ms(3),
            chan: Chan(1),
            link: Link::Up,
        },
        InputRef::Reply {
            at: ms(4),
            id: 41,
            reply: Reply::Response {
                status: 202,
                body: b"",
            },
        },
        InputRef::Reply {
            at: ms(4),
            id: 42,
            reply: Reply::Response {
                status: 200,
                body: b"{\"orderId\":\"1\"}",
            },
        },
        InputRef::Reply {
            at: ms(5),
            id: 43,
            reply: Reply::Lost { sent: true },
        },
        InputRef::Reply {
            at: ms(5),
            id: 44,
            reply: Reply::Timeout,
        },
        InputRef::Tick { at: ms(4) },
    ];
    for i in &inputs {
        let b = bin_prot::to_vec(i);
        assert_eq!(bin_prot::from_slice::<InputRef<'_>>(&b).as_ref(), Ok(i));
    }
    assert_eq!(
        bin_prot::digest::<InputRef<'_>>().to_string(),
        "afcadb45403a2fd3f9d64ffdd1764754"
    );
}

#[test]
fn voi_change_is_a_fault() {
    let mut b = Book::new();
    assert!(b.submit(order(1, "10")));
    b.ack(1, "a");
    b.ack(1, "b");
    assert_eq!(
        b.out.close,
        [Close::All(Why::Fault(Fault::VoiChanged(ClientOrderId(1))))]
    );
}

#[test]
fn stray_and_ignored_are_counted() {
    let mut b = Book::new();
    b.ack(9, "a");
    assert!(b.submit(order(1, "10")));
    b.ack(1, "a");
    b.orders.apply(
        Fact::Nack {
            coid: ClientOrderId(1),
            code: 1,
            text: "late".to_owned(),
            venue_ts: None,
        },
        T0,
        &mut b.out,
    );
    let s = b.orders.stats();
    assert_eq!((s.stray, s.ignored), (1, 1));
    assert_eq!(
        b.orders.get(ClientOrderId(1)).map(|e| e.state),
        Some(State::Working)
    );
}

#[test]
fn foreign_fill_and_prune() {
    let mut b = Book::new();
    b.orders.apply(
        Fact::Fill {
            coid: None,
            fill: fill("zz", "x1", "10"),
        },
        T0,
        &mut b.out,
    );
    assert!(matches!(
        b.take()[..],
        [Event::Report(Report::ForeignFill(_))]
    ));
    assert!(b.submit(order(1, "10")));
    b.ack(1, "a");
    let f = Fact::Fill {
        coid: None,
        fill: fill("a", "x2", "10"),
    };
    b.orders.apply(f.clone(), T0, &mut b.out);
    b.orders.apply(f.clone(), T0, &mut b.out);
    assert_eq!(b.orders.stats().duplicate_fills, 1);
    b.orders.prune();
    assert!(b.orders.get(ClientOrderId(1)).is_none());
    assert!(b.orders.coid_of(&voi("a")).is_none());
}

#[test]
fn reconcile_reports_gaps_and_lost_amends() {
    let mut b = Book::new();
    assert!(b.submit(order(1, "20")));
    b.ack(1, "a");
    b.take();
    let open = Open {
        coid: Some(ClientOrderId(1)),
        voi: voi("a"),
        instrument: perp(),
        side: Side::Buy,
        kind: OrderKind::Limit(Px::lit("101")),
        qty: Qty::lit("30"),
        filled: Qty::lit("10"),
    };
    b.orders.reconcile(&[open], [], T0, &mut b.out);
    let ev = b.take();
    assert!(
        matches!(
            &ev[..],
            [
                Event::Report(Report::FillGap { .. }),
                Event::Order(OrderEvent::Amended { .. })
            ]
        ),
        "{ev:?}"
    );
    let e = b.orders.get(ClientOrderId(1)).expect("entry");
    assert_eq!((e.order.qty, e.state), (Qty::lit("30"), State::Working));
}

#[test]
fn amend_below_filled_is_a_fault() {
    let mut b = Book::new();
    assert!(b.submit(order(1, "30")));
    b.ack(1, "a");
    let f = Fact::Fill {
        coid: Some(ClientOrderId(1)),
        fill: fill("a", "x1", "20"),
    };
    b.orders.apply(f, T0, &mut b.out);
    b.orders.apply(
        Fact::Amended {
            coid: Some(ClientOrderId(1)),
            voi: None,
            px: Px::lit("100"),
            qty: Qty::lit("10"),
            venue_ts: None,
        },
        T0,
        &mut b.out,
    );
    assert_eq!(
        b.out.close,
        [Close::All(Why::Fault(Fault::Overfill(ClientOrderId(1))))]
    );
}

#[test]
fn unaddressable_until_acked() {
    let mut b = Book::new();
    assert!(b.submit(order(1, "10")));
    let mut g = Gate {
        caps: CAPS,
        instrument: Some(&b.inst),
        ready: true,
        budget: &mut b.budget,
    };
    assert!(
        b.orders
            .cancel(T0, ClientOrderId(1), &mut g, &mut b.out)
            .is_none()
    );
    assert!(matches!(
        b.take()[..],
        [Event::Order(OrderEvent::CancelRejected { .. })]
    ));
}

#[test]
fn heartbeat() {
    let mut s = Session::new(Chan(3), Span::seconds(5));
    let mut out = Out::default();
    assert_eq!(s.deadline(), None);
    s.up(T0, &mut out);
    assert_eq!(s.deadline(), Some(ms(5_000)));
    assert!(!s.tick(ms(4_999), &mut out));
    assert!(s.tick(ms(5_000), &mut out));
    s.recv(ms(6_000));
    assert_eq!(s.deadline(), Some(ms(10_000)));
    assert!(s.tick(ms(10_000), &mut out));
    assert!(!s.tick(ms(16_000), &mut out));
    assert_eq!(out.close, [Close::Chan(Chan(3), Why::Heartbeat)]);
    assert_eq!(s.deadline(), None);
}
