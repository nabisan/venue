use fixed::Fixed;
use time_ns::{Span, Time};
use venue::budget::Budget;
use venue::orders::{Fact, Gate, Orders};
use venue::{
    Address, Amend, Basis, Caps, ClientOrderId, Event, Flags, Gap, Instrument, InstrumentId,
    InstrumentKind, Kinds, Margin, Open, Order, OrderEvent, OrderKind, Out, Px, Qty, Reject, Sep,
    Side, Symbol, Then, Tif, Value, VenueId, VenueOrderId,
};

pub(crate) const T0: Time = Time::from_unix_ns(1_800_000_000_000_000_000);

pub(crate) const CAPS: Caps = Caps {
    kinds: Kinds {
        market: true,
        ioc: true,
        fok: true,
        stop: true,
        trail: true,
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

fn sym(s: &str) -> Symbol {
    Symbol::new(s).expect("symbol")
}

pub(crate) fn perp() -> InstrumentId {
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

pub(crate) fn num(x: Fixed<9>) -> String {
    let s = x.to_string();
    let s = s.trim_end_matches('0');
    s.strip_suffix('.').unwrap_or(s).to_owned()
}

pub(crate) fn stop(trigger: &str, then: Then) -> OrderKind {
    OrderKind::Stop {
        trigger: Px::lit(trigger),
        on: Basis::Last,
        then,
    }
}

pub(crate) fn trail(gap: Gap, step: &str, then: Then) -> OrderKind {
    OrderKind::Trail {
        gap,
        step: Px::lit(step),
        on: Basis::Last,
        then,
    }
}

pub(crate) fn within(d: &str) -> Then {
    Then::Within(Px::lit(d))
}

pub(crate) fn amount(a: &str) -> Gap {
    Gap::Amount(Px::lit(a))
}

pub(crate) fn fraction(f: &str) -> Gap {
    Gap::Fraction(Fixed::lit(f))
}

pub(crate) fn order(coid: u64, side: Side, qty: &str, kind: OrderKind) -> Order {
    Order {
        coid: ClientOrderId(coid),
        instrument: perp(),
        side,
        qty: Qty::lit(qty),
        kind,
        tif: Tif::Gtc,
        post_only: false,
        reduce_only: false,
    }
}

fn then_text(t: Then) -> String {
    match t {
        Then::Market => "then market".to_owned(),
        Then::Within(d) => format!("then within {}", num(d)),
    }
}

fn basis(b: Basis) -> &'static str {
    match b {
        Basis::Last => "",
        Basis::Mark => " on mark",
        Basis::Index => " on index",
    }
}

pub(crate) fn kind(k: OrderKind) -> String {
    match k {
        OrderKind::Limit(px) => format!("limit {}", num(px)),
        OrderKind::Market => "market".to_owned(),
        OrderKind::Stop { trigger, on, then } => {
            format!("stop {}{} {}", num(trigger), basis(on), then_text(then))
        }
        OrderKind::Trail {
            gap,
            step,
            on,
            then,
        } => {
            let gap = match gap {
                Gap::Amount(a) => num(a),
                Gap::Fraction(f) => format!("{} %", num(f * 100)),
            };
            format!(
                "trail {gap} step {}{} {}",
                num(step),
                basis(on),
                then_text(then)
            )
        }
    }
}

pub(crate) fn text(o: &Order) -> String {
    let mut s = format!("{} {} {}", o.side, num(o.qty), kind(o.kind));
    if o.tif != Tif::Gtc {
        s.push_str(match o.tif {
            Tif::Gtc => "",
            Tif::Ioc => " ioc",
            Tif::Fok => " fok",
        });
    }
    if o.post_only {
        s.push_str(" post-only");
    }
    s
}

fn reason(r: &Reject) -> String {
    match r {
        Reject::Venue { code, text } => format!("venue {code} {text}"),
        Reject::Denied(d) => format!("denied {d:?}"),
        Reject::Lost => "lost".to_owned(),
    }
}

fn event(e: &Event) -> String {
    let Event::Order(o) = e else {
        return format!("{e:?}");
    };
    match o {
        OrderEvent::Accepted { coid, .. } => format!("accepted {coid}"),
        OrderEvent::Rejected {
            coid, reason: r, ..
        } => format!("rejected {coid} {}", reason(r)),
        OrderEvent::Unknown { coid, .. } => format!("unknown {coid}"),
        OrderEvent::Filled { coid, fill, leaves } => format!(
            "filled {coid} {} @ {} leaves {}",
            num(fill.qty),
            num(fill.px),
            num(*leaves)
        ),
        OrderEvent::Amended { coid, px, qty, .. } => {
            format!("amended {coid} px {} qty {}", num(*px), num(*qty))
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
            format!("triggered {coid} at {}", num(*trigger))
        }
    }
}

pub(crate) struct Desk {
    pub(crate) orders: Orders,
    pub(crate) out: Out,
    caps: Caps,
    budget: Budget,
    inst: Instrument,
}

impl Desk {
    pub(crate) fn new(caps: Caps) -> Desk {
        Desk {
            orders: Orders::new(Span::seconds(2)),
            out: Out::default(),
            caps,
            budget: Budget::unlimited(),
            inst: instrument(),
        }
    }

    fn flush(&mut self) {
        for e in std::mem::take(&mut self.out.events) {
            println!("  {}", event(&e));
        }
        for c in std::mem::take(&mut self.out.close) {
            println!("  close {c:?}");
        }
    }

    pub(crate) fn submit(&mut self, o: Order) {
        println!("> submit {} {}", o.coid, text(&o));
        let mut g = Gate {
            caps: self.caps,
            instrument: Some(&self.inst),
            ready: true,
            budget: &mut self.budget,
        };
        if self.orders.submit(T0, o, &mut g, &mut self.out) {
            println!("  sent");
        }
        self.flush();
    }

    pub(crate) fn amend(&mut self, coid: u64, px: Option<&str>, qty: Option<&str>) {
        let (px, qty) = (px.map(Px::lit), qty.map(Qty::lit));
        print!("> amend c{coid}");
        if let Some(p) = px {
            print!(" px {}", num(p));
        }
        if let Some(q) = qty {
            print!(" qty {}", num(q));
        }
        println!();
        let mut g = Gate {
            caps: self.caps,
            instrument: Some(&self.inst),
            ready: true,
            budget: &mut self.budget,
        };
        let sent = self
            .orders
            .amend(T0, ClientOrderId(coid), px, qty, &mut g, &mut self.out);
        if sent.is_some() {
            println!("  sent");
        }
        self.flush();
    }

    pub(crate) fn cancel(&mut self, coid: u64) {
        println!("> cancel c{coid}");
        let mut g = Gate {
            caps: self.caps,
            instrument: Some(&self.inst),
            ready: true,
            budget: &mut self.budget,
        };
        let sent = self
            .orders
            .cancel(T0, ClientOrderId(coid), &mut g, &mut self.out);
        if sent.is_some() {
            println!("  sent");
        }
        self.flush();
    }

    pub(crate) fn venue(&mut self, what: &str, f: Fact) {
        println!("< {what}");
        self.orders.apply(f, T0, &mut self.out);
        self.flush();
    }

    pub(crate) fn reconcile(&mut self, what: &str, open: &[Open]) {
        println!("< open at the venue: {what}");
        self.orders.reconcile(open, [], T0, &mut self.out);
        self.flush();
    }

    pub(crate) fn ack(&mut self, coid: u64) {
        let f = Fact::Ack {
            coid: ClientOrderId(coid),
            voi: voi(coid),
            venue_ts: None,
        };
        self.venue(&format!("ack c{coid}"), f);
    }

    pub(crate) fn amended(&mut self, coid: u64, px: &str, qty: &str) {
        let f = Fact::Amended {
            coid: Some(ClientOrderId(coid)),
            voi: None,
            px: Px::lit(px),
            qty: Qty::lit(qty),
            venue_ts: None,
        };
        self.venue(&format!("amended c{coid} px {px} qty {qty}"), f);
    }

    pub(crate) fn triggered(&mut self, coid: u64, trigger: &str) {
        let f = Fact::Triggered {
            coid: Some(ClientOrderId(coid)),
            voi: None,
            trigger: Px::lit(trigger),
            venue_ts: None,
        };
        self.venue(&format!("triggered c{coid} at {trigger}"), f);
    }

    pub(crate) fn show(&self, coid: u64) {
        match self.orders.get(ClientOrderId(coid)) {
            Some(e) => println!(
                "  c{coid}: {:?}, {} of {}, {}",
                e.state,
                num(e.filled),
                num(e.order.qty),
                kind(e.order.kind)
            ),
            None => println!("  c{coid}: none"),
        }
    }
}

pub(crate) fn voi(coid: u64) -> VenueOrderId {
    VenueOrderId::new(&format!("v{coid}")).expect("voi")
}
