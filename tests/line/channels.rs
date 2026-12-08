use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::Future;
use std::rc::Rc;

use async_kernel::{Config as KernelConfig, Handle, Ivar, PipeReader, PipeWriter, Scheduler, pipe};
use expect_test::expect;
use persistent_connection::Closable;
use time_ns::{Span, Time};
use venue::shell::{self, Conn, Fetch, Kind, Links};
use venue::{
    Adapter, Answer, Caps, Chan, Command, Event, Frame, Frames, InputRef, Link, Method, Out, Reply,
    Request, SessionEvent, Ts, Why,
};

use crate::adapter::CAPS;

const START: Time = Time::from_unix_ns(1_800_000_000_000_000_000);
const ORDERS: Chan = Chan(2);
const FEED: Chan = Chan(5);

#[derive(Debug, Default)]
struct Two {
    next: u64,
}

impl Adapter for Two {
    fn caps(&self) -> Caps {
        CAPS
    }

    fn channels(&self) -> &[Chan] {
        &[ORDERS, FEED]
    }

    fn command(&mut self, _: Time, _: Command, _: &mut Out) {}

    fn frame(&mut self, _: Time, chan: Chan, f: Frame<'_>, out: &mut Out) {
        match f {
            Frame::Text("req") => {
                self.next += 1;
                out.request(Request {
                    id: self.next,
                    method: Method::Get,
                    target: format!("/orders/{}", self.next),
                    body: Vec::new(),
                });
            }
            Frame::Text("bye") => out.close(chan, Why::Link("bye".to_owned())),
            Frame::Text(s) => out
                .frames
                .text(chan, |b| write!(b, "echo {s}").expect("String write")),
            Frame::Binary(_) => {}
        }
    }

    fn link(&mut self, now: Time, chan: Chan, link: &Link, out: &mut Out) {
        let ts = Ts::local(now);
        match link {
            Link::Up => {
                out.emit(Event::Session(SessionEvent::Up { ts }));
                out.frames.text(chan, |b| {
                    write!(b, "hello {}", chan.0).expect("String write");
                });
            }
            Link::Down { why } => out.emit(Event::Session(SessionEvent::Down {
                why: Why::Link(why.clone()),
                ts,
            })),
        }
    }

    fn reply(&mut self, _: Time, id: u64, reply: Reply<'_>, out: &mut Out) {
        out.frames.text(ORDERS, |b| {
            match reply {
                Reply::Response { status, body } => write!(
                    b,
                    "reply {id} {status} {}",
                    std::str::from_utf8(body).expect("utf-8")
                ),
                Reply::Lost { sent } => write!(b, "reply {id} lost {sent}"),
                Reply::Timeout => write!(b, "reply {id} timeout"),
            }
            .expect("String write");
        });
    }

    fn tick(&mut self, _: Time, _: &mut Out) {}

    fn deadline(&self) -> Option<Time> {
        None
    }
}

struct Inner {
    chan: Chan,
    rx: RefCell<Option<PipeReader<String>>>,
    closed: Ivar<()>,
    sent: PipeWriter<(Chan, String)>,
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
        let r = match f {
            _ if self.is_closed() => Err("closed".to_owned()),
            Frame::Text(s) => self
                .0
                .sent
                .write((self.0.chan, s.to_owned()))
                .map_err(|_| "test ended".to_owned()),
            Frame::Binary(_) => Err("binary".to_owned()),
        };
        std::future::ready(r)
    }
}

struct Http;

impl Fetch for Http {
    fn fetch(&self, r: Request) -> impl Future<Output = Answer> + 'static {
        std::future::ready(Answer::Response {
            status: 200,
            body: format!("ok {} {}", r.method.as_str(), r.target).into_bytes(),
        })
    }
}

fn at(t: Time) -> String {
    let ms = t.checked_since(START).expect("after start").ns() / 1_000_000;
    format!("{:>3}.{:03}", ms / 1000, ms % 1000)
}

fn show(i: &InputRef<'_>) -> String {
    let what = match i {
        InputRef::Command { .. } => "command".to_owned(),
        InputRef::Frame { chan, frame, .. } => match frame {
            Frame::Text(s) => format!("{chan} frame {s}"),
            Frame::Binary(b) => format!("{chan} frame {b:?}"),
        },
        InputRef::Link { chan, link, .. } => match link {
            Link::Up => format!("{chan} up"),
            Link::Down { why } => format!("{chan} down {why}"),
        },
        InputRef::Reply { id, reply, .. } => match reply {
            Reply::Response { status, body } => {
                format!("reply {id} {status} {}", String::from_utf8_lossy(body))
            }
            Reply::Lost { sent } => format!("reply {id} lost {sent}"),
            Reply::Timeout => format!("reply {id} timeout"),
        },
        InputRef::Tick { .. } => "tick".to_owned(),
    };
    format!("{} in  {what}", at(i.at()))
}

#[derive(Default)]
struct Server {
    to: BTreeMap<Chan, PipeWriter<String>>,
}

impl Server {
    fn say(&self, chan: Chan, s: &str) {
        self.to[&chan].write(s.to_owned()).expect("client reads");
    }
}

struct Wire {
    h: Handle,
    sent: PipeReader<(Chan, String)>,
    events: PipeReader<Event>,
    log: Rc<RefCell<Vec<String>>>,
    frames: Vec<(Chan, String)>,
    seen: Vec<Event>,
}

impl Wire {
    fn now(&self) -> String {
        at(self.h.time_source().now())
    }

    async fn sent(&mut self, want: &str) {
        while let Some((chan, s)) = self.sent.read().await {
            self.log
                .borrow_mut()
                .push(format!("{} out {chan} {s}", self.now()));
            let hit = s == want;
            self.frames.push((chan, s));
            if hit {
                return;
            }
        }
        panic!("sent pipe closed");
    }

    async fn event(&mut self, done: impl Fn(&Event) -> bool) {
        while let Some(e) = self.events.read().await {
            let stop = done(&e);
            self.seen.push(e);
            if stop {
                return;
            }
        }
        panic!("event pipe closed");
    }
}

fn up(e: &Event) -> bool {
    matches!(e, Event::Session(SessionEvent::Up { .. }))
}

fn down(e: &Event) -> bool {
    matches!(e, Event::Session(SessionEvent::Down { .. }))
}

async fn session(h: Handle) {
    let server = Rc::new(RefCell::new(Server::default()));
    let (sent_tx, sent) = pipe(1024);
    let (commands, cmd_rx) = pipe(64);
    let (ev_tx, events) = pipe(1024);
    let journal = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::new(RefCell::new(Vec::new()));
    let (tap_journal, tap_log) = (journal.clone(), log.clone());
    let shared = server.clone();
    let connect = move |chan: Chan| {
        let (tx, rx) = pipe(64);
        shared.borrow_mut().to.insert(chan, tx);
        let sent = sent_tx.clone();
        async move {
            Ok::<Mem, String>(Mem(Rc::new(Inner {
                chan,
                rx: RefCell::new(Some(rx)),
                closed: Ivar::new(),
                sent,
            })))
        }
    };
    let links = Links {
        connect,
        fetch: Http,
        retry: Span::seconds(1),
    };
    let task = h.spawn(shell::run(
        h.clone(),
        Two::default(),
        links,
        cmd_rx,
        ev_tx,
        move |i: &InputRef<'_>| {
            bin_prot::frame::write(i, &mut tap_journal.borrow_mut());
            tap_log.borrow_mut().push(show(i));
        },
    ));
    let mut w = Wire {
        h: h.clone(),
        sent,
        events,
        log,
        frames: Vec::new(),
        seen: Vec::new(),
    };
    w.event(up).await;
    w.event(up).await;
    w.sent("hello 5").await;
    server.borrow().say(FEED, "tick 1");
    w.sent("echo tick 1").await;
    server.borrow().say(ORDERS, "req");
    w.sent("reply 1 200 ok GET /orders/1").await;
    server.borrow().say(FEED, "bye");
    w.event(down).await;
    server.borrow().say(ORDERS, "req");
    w.sent("reply 2 200 ok GET /orders/2").await;
    w.event(up).await;
    w.sent("hello 5").await;
    server.borrow().say(FEED, "tick 2");
    w.sent("echo tick 2").await;
    commands.close();
    task.await;
    for line in w.log.borrow().iter() {
        println!("{line}");
    }
    let mut replayed = Two::default();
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
    let frames: Vec<(Chan, String)> = frames_of(&out.frames);
    assert_eq!(out.events, w.seen, "replay reproduces the live events");
    assert_eq!(frames, w.frames, "replay reproduces the sent frames");
    println!(
        "replayed {n} inputs: {} events, {} frames identical",
        w.seen.len(),
        frames.len()
    );
}

fn frames_of(f: &Frames) -> Vec<(Chan, String)> {
    f.iter()
        .map(|(c, f)| (c, String::from_utf8_lossy(f.bytes()).into_owned()))
        .collect()
}

pub(crate) fn channels() {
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
          0.000 in  chan 2 up
          0.000 in  chan 5 up
          0.000 out chan 2 hello 2
          0.000 out chan 5 hello 5
          0.000 in  chan 5 frame tick 1
          0.000 out chan 5 echo tick 1
          0.000 in  chan 2 frame req
          0.000 in  reply 1 200 ok GET /orders/1
          0.000 out chan 2 reply 1 200 ok GET /orders/1
          0.000 in  chan 5 frame bye
          0.000 in  chan 5 down link: bye
          0.000 in  chan 2 frame req
          0.000 in  reply 2 200 ok GET /orders/2
          0.000 out chan 2 reply 2 200 ok GET /orders/2
          0.802 in  chan 5 up
          0.802 out chan 5 hello 5
          0.802 in  chan 5 frame tick 2
          0.802 out chan 5 echo tick 2
        replayed 11 inputs: 4 events, 7 frames identical
        "
    );
}
