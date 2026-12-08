use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use async_kernel::{Config as KernelConfig, Handle, Ivar, PipeReader, PipeWriter, Scheduler, pipe};
use expect_test::expect;
use persistent_connection::Closable;
use time_ns::{Span, Time};
use venue::mock::{Exchange, Note, Target};
use venue::shell::{self, Conn, Kind, Links, NoFetch};
use venue::suite::{self, Names, Sim};
use venue::{
    Adapter, Chan, ClientOrderId, Command, Event, Frame, Frames, InputRef, Liquidity, Order,
    OrderEvent, OrderKind, Out, Px, Qty, SessionEvent, Side, Tif,
};

use crate::adapter::Line;
use crate::sim::LineSim;

const START: Time = Time::from_unix_ns(1_800_000_000_000_000_000);

struct Venue {
    ex: Exchange,
    sim: LineSim,
    to_client: Option<PipeWriter<String>>,
    frames: Frames,
    notes: Vec<Note>,
}

impl Venue {
    fn new() -> Venue {
        Venue {
            ex: Exchange::new(suite::instruments()),
            sim: LineSim::default(),
            to_client: None,
            frames: Frames::default(),
            notes: Vec::new(),
        }
    }

    fn flush(&mut self) {
        self.ex.take_notes(&mut self.notes);
        for n in self.notes.drain(..) {
            self.sim.note(&self.ex, START, &n, &mut self.frames);
        }
        if let Some(tx) = &self.to_client {
            for (_, f) in self.frames.iter() {
                if let Frame::Text(s) = f {
                    let _ = tx.write(s.to_owned());
                }
            }
        }
        self.frames.clear();
    }

    fn accept(&mut self) -> PipeReader<String> {
        let (tx, rx) = pipe(1024);
        self.to_client = Some(tx);
        self.sim.link_up(&mut self.ex);
        rx
    }

    fn kill(&mut self) {
        if let Some(tx) = self.to_client.take() {
            tx.close();
        }
        self.ex.disconnect();
    }

    fn fill(&mut self, coid: u64, qty: &str) {
        let label = format!("{}.{coid}", suite::settings().tag.as_str());
        self.ex.fill(
            &Target::Label(label),
            Px::lit("100"),
            Qty::lit(qty),
            Liquidity::Maker,
        );
        self.flush();
    }
}

struct Inner {
    venue: Rc<RefCell<Venue>>,
    rx: RefCell<Option<PipeReader<String>>>,
    closed: Ivar<()>,
}

#[derive(Clone)]
struct Mem(Rc<Inner>);

impl Closable for Mem {
    async fn close(&self) {
        let _ = self.0.closed.fill(());
    }

    fn is_closed(&self) -> bool {
        self.0.closed.is_full()
    }

    fn close_finished(&self) -> impl Future<Output = ()> + 'static {
        self.0.closed.read()
    }
}

impl Conn for Mem {
    fn recv(&self, mut buf: Vec<u8>) -> impl Future<Output = (Vec<u8>, Option<Kind>)> + 'static {
        let me = self.clone();
        async move {
            let Some(mut rx) = me.0.rx.borrow_mut().take() else {
                return (buf, None);
            };
            let r = rx.read().await;
            *me.0.rx.borrow_mut() = Some(rx);
            match r {
                Some(s) => {
                    buf.clear();
                    buf.extend_from_slice(s.as_bytes());
                    (buf, Some(Kind::Text))
                }
                None => (buf, None),
            }
        }
    }

    fn send(&self, f: Frame<'_>) -> impl Future<Output = Result<(), String>> {
        let r = if self.is_closed() {
            Err("closed".to_owned())
        } else {
            let mut v = self.0.venue.borrow_mut();
            let v = &mut *v;
            v.sim.frame(&mut v.ex, START, Chan(0), f, &mut v.frames);
            v.flush();
            Ok(())
        };
        std::future::ready(r)
    }
}

fn at(h: &Handle) -> String {
    let ms = h
        .time_source()
        .now()
        .checked_since(START)
        .expect("after start")
        .ns()
        / 1_000_000;
    format!("{:>3}.{:03}", ms / 1000, ms % 1000)
}

struct Engine {
    h: Handle,
    events: PipeReader<Event>,
    names: Names,
    seen: Vec<Event>,
}

impl Engine {
    async fn until(&mut self, done: impl Fn(&Event) -> bool) {
        while let Some(e) = self.events.read().await {
            println!("{} {}", at(&self.h), self.names.event(&e));
            let stop = done(&e);
            self.seen.push(e);
            if stop {
                return;
            }
        }
        panic!("event pipe closed");
    }
}

fn ready(e: &Event) -> bool {
    matches!(e, Event::Session(SessionEvent::Ready { .. }))
}

fn order(coid: u64) -> Order {
    Order {
        coid: ClientOrderId(coid),
        instrument: suite::perp(),
        side: Side::Buy,
        qty: Qty::lit("10"),
        kind: OrderKind::Limit(Px::lit("100")),
        tif: Tif::Gtc,
        post_only: false,
        reduce_only: false,
    }
}

async fn session(h: Handle) {
    let venue = Rc::new(RefCell::new(Venue::new()));
    let (commands, cmd_rx) = pipe(64);
    let (ev_tx, events) = pipe(1024);
    let journal = Rc::new(RefCell::new(Vec::new()));
    let tap = journal.clone();
    let settings = suite::settings();
    let ins = suite::instruments();
    let shared = venue.clone();
    let connect = move |_: Chan| {
        let v = shared.clone();
        async move {
            let rx = v.borrow_mut().accept();
            Ok::<Mem, String>(Mem(Rc::new(Inner {
                venue: v,
                rx: RefCell::new(Some(rx)),
                closed: Ivar::new(),
            })))
        }
    };
    let links = Links {
        connect,
        fetch: NoFetch,
        retry: Span::seconds(1),
    };
    let task = h.spawn(shell::run(
        h.clone(),
        Line::new(&settings, &ins),
        links,
        cmd_rx,
        ev_tx,
        move |i: &InputRef<'_>| bin_prot::frame::write(i, &mut tap.borrow_mut()),
    ));
    let mut eng = Engine {
        h: h.clone(),
        events,
        names: Names::default(),
        seen: Vec::new(),
    };
    eng.until(ready).await;
    commands
        .write(Command::Submit(order(1)))
        .expect("shell reads commands");
    eng.until(|e| matches!(e, Event::Order(OrderEvent::Accepted { .. })))
        .await;
    venue.borrow_mut().fill(1, "4");
    eng.until(|e| matches!(e, Event::Order(OrderEvent::Filled { .. })))
        .await;
    println!("{} venue drops the link", at(&h));
    venue.borrow_mut().kill();
    venue.borrow_mut().fill(1, "3");
    eng.until(ready).await;
    venue.borrow_mut().fill(1, "3");
    eng.until(|e| matches!(e, Event::Order(OrderEvent::Filled { leaves, .. }) if leaves.is_zero()))
        .await;
    commands.close();
    drop(task.await);
    let mut replayed = Line::new(&settings, &ins);
    let mut out = Out::default();
    let mut rest = &journal.borrow()[..];
    let mut n = 0;
    while !rest.is_empty() {
        let (head, body) = rest.split_at(bin_prot::frame::HEADER);
        let len =
            usize::try_from(u64::from_le_bytes(head.try_into().expect("header"))).expect("fits");
        let (one, tail) = body.split_at(len);
        rest = tail;
        let i: InputRef<'_> = bin_prot::from_slice(one).expect("record");
        replayed.input(&i, &mut out);
        n += 1;
    }
    assert_eq!(out.events, eng.seen, "replay reproduces the live events");
    println!("replayed {n} inputs: {} events identical", eng.seen.len());
}

pub(crate) fn reconnect() {
    let mut s = Scheduler::new(&KernelConfig::default(), START).expect("scheduler");
    let h = s.handle();
    let limit = h
        .time_source()
        .with_timeout(Span::minutes(1), session(h.clone()));
    s.block_on(limit)
        .expect("runs")
        .expect("finishes within a minute");
    expect!(
        r"
          0.000 up
          0.000 syncing
          0.000 ready
          0.000 accepted c1 v1
          0.000 filled c1 x1 4 @ 100 leaves 6 Maker
          0.000 venue drops the link
          0.000 down link
          1.213 up
          1.213 syncing
          1.213 filled c1 x2 3 @ 100 leaves 3 Maker
          1.213 ready
          1.213 filled c1 x3 3 @ 100 leaves 0 Maker
        replayed 14 inputs: 11 events identical
        "
    );
}
