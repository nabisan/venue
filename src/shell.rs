use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::rc::Rc;
use std::task::Poll;

use async_kernel::{Handle, PipeReader, PipeWriter, Task, TimeSource, pipe};
use persistent_connection::{Closable, Config, Persistent};
use time_ns::Span;

use crate::adapter::{Adapter, Answer, Chan, Close, Frame, InputRef, Link, Out, Request};
use crate::event::{Event, Why};
use crate::model::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Binary,
}

pub trait Conn: Closable {
    fn recv(&self, buf: Vec<u8>) -> impl Future<Output = (Vec<u8>, Option<Kind>)> + 'static;
    fn send(&self, f: Frame<'_>) -> impl Future<Output = Result<(), String>>;

    fn why(&self) -> Option<String> {
        None
    }
}

pub trait Fetch: 'static {
    fn fetch(&self, r: Request) -> impl Future<Output = Answer> + 'static;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoFetch;

impl Fetch for NoFetch {
    fn fetch(&self, _: Request) -> impl Future<Output = Answer> + 'static {
        std::future::ready(Answer::Lost { sent: false })
    }
}

type Spare = Rc<RefCell<Vec<Vec<u8>>>>;

enum Msg<C> {
    Up(Chan, u64, C),
    Recv(Chan, u64, Vec<u8>, Kind),
    Down(Chan, u64, String),
    Reply(u64, Answer),
}

enum Wake<C> {
    Msg(Option<Msg<C>>),
    Cmd(Option<Command>),
    Tick,
}

enum Flow {
    Go,
    Stop,
}

async fn channel<C: Conn>(
    p: Persistent<C, String>,
    chan: Chan,
    tx: PipeWriter<Msg<C>>,
    spare: Spare,
) {
    let mut generation = 0;
    while let Some(conn) = p.connected().await {
        generation += 1;
        if tx.write(Msg::Up(chan, generation, conn.clone())).is_err() {
            conn.close().await;
            return;
        }
        loop {
            let buf = spare.borrow_mut().pop().unwrap_or_default();
            let got = {
                let mut recv = pin!(conn.recv(buf));
                let mut closed = pin!(conn.close_finished());
                poll_fn(|cx| {
                    if let Poll::Ready(r) = recv.as_mut().poll(cx) {
                        return Poll::Ready(Some(r));
                    }
                    if closed.as_mut().poll(cx).is_ready() {
                        return Poll::Ready(None);
                    }
                    Poll::Pending
                })
                .await
            };
            match got {
                Some((b, Some(kind))) => {
                    if tx.write(Msg::Recv(chan, generation, b, kind)).is_err() {
                        conn.close().await;
                        return;
                    }
                }
                Some((b, None)) => {
                    spare.borrow_mut().push(b);
                    let why = conn.why().unwrap_or_else(|| "closed by peer".to_owned());
                    let _ = tx.write(Msg::Down(chan, generation, why));
                    break;
                }
                None => {
                    let _ = tx.write(Msg::Down(chan, generation, "closed".to_owned()));
                    break;
                }
            }
        }
        conn.close().await;
    }
}

struct Shell<A, C, X, T> {
    adapter: A,
    tap: T,
    h: Handle,
    fetch: Rc<X>,
    tx: PipeWriter<Msg<C>>,
    events: PipeWriter<Event>,
    out: Out,
    ts: TimeSource,
    up: BTreeMap<Chan, (u64, C)>,
    spare: Spare,
}

impl<A: Adapter, C: Conn, X: Fetch, T: FnMut(&InputRef<'_>)> Shell<A, C, X, T> {
    fn input(&mut self, i: &InputRef<'_>) {
        (self.tap)(i);
        self.adapter.input(i, &mut self.out);
    }

    fn msg(&mut self, m: Msg<C>) {
        let at = self.ts.now();
        match m {
            Msg::Up(chan, generation, conn) => {
                self.up.insert(chan, (generation, conn));
                self.input(&InputRef::Link {
                    at,
                    chan,
                    link: Link::Up,
                });
            }
            Msg::Recv(chan, generation, b, kind) => {
                if self.up.get(&chan).is_some_and(|(g, _)| *g == generation) {
                    let frame = match kind {
                        Kind::Binary => Some(Frame::Binary(&b)),
                        Kind::Text => std::str::from_utf8(&b).ok().map(Frame::Text),
                    };
                    match frame {
                        Some(frame) => self.input(&InputRef::Frame { at, chan, frame }),
                        None => self
                            .out
                            .close(chan, Why::Link("text frame is not utf-8".to_owned())),
                    }
                }
                self.spare.borrow_mut().push(b);
            }
            Msg::Down(chan, generation, why) => {
                if self.up.get(&chan).is_some_and(|(g, _)| *g == generation) {
                    self.up.remove(&chan);
                    self.input(&InputRef::Link {
                        at,
                        chan,
                        link: Link::Down { why },
                    });
                }
            }
            Msg::Reply(id, answer) => self.input(&InputRef::Reply {
                at,
                id,
                reply: answer.reply(),
            }),
        }
    }

    fn request(&self, r: Request) {
        let tx = self.tx.clone();
        let fetch = Rc::clone(&self.fetch);
        drop(self.h.spawn(async move {
            let id = r.id;
            let answer = fetch.fetch(r).await;
            let _ = tx.write(Msg::Reply(id, answer));
        }));
    }

    async fn flush(&mut self) -> Flow {
        loop {
            let mut closing: Vec<(Chan, String)> = Vec::new();
            for i in 0..self.out.frames.len() {
                let (chan, f) = self.out.frames.get(i);
                if closing.iter().any(|(c, _)| *c == chan) {
                    continue;
                }
                if let Some((_, conn)) = self.up.get(&chan)
                    && let Err(e) = conn.send(f).await
                {
                    closing.push((chan, e));
                }
            }
            for r in std::mem::take(&mut self.out.requests) {
                self.request(r);
            }
            let mut flow = Flow::Go;
            for e in self.out.events.drain(..) {
                if self.events.write(e).is_err() {
                    flow = Flow::Stop;
                }
            }
            for c in self.out.close.drain(..) {
                match c {
                    Close::Chan(chan, why) => closing.push((chan, why.to_string())),
                    Close::All(why) => {
                        closing.extend(self.up.keys().map(|chan| (*chan, why.to_string())));
                    }
                }
            }
            self.out.clear();
            if let Flow::Stop = flow {
                return flow;
            }
            if closing.is_empty() {
                return Flow::Go;
            }
            for (chan, why) in closing {
                if let Some((_, conn)) = self.up.remove(&chan) {
                    conn.close().await;
                    let at = self.ts.now();
                    self.input(&InputRef::Link {
                        at,
                        chan,
                        link: Link::Down { why },
                    });
                }
            }
        }
    }

    async fn serve(&mut self, rx: &mut PipeReader<Msg<C>>, commands: &mut PipeReader<Command>) {
        loop {
            let deadline = self.adapter.deadline();
            let w = {
                let mut msg = pin!(rx.read());
                let mut cmd = pin!(commands.read());
                let mut sleep = pin!(deadline.map(|d| self.ts.at(d)));
                poll_fn(|cx| {
                    if let Poll::Ready(m) = msg.as_mut().poll(cx) {
                        return Poll::Ready(Wake::Msg(m));
                    }
                    if let Poll::Ready(c) = cmd.as_mut().poll(cx) {
                        return Poll::Ready(Wake::Cmd(c));
                    }
                    if let Some(s) = sleep.as_mut().as_pin_mut()
                        && s.poll(cx).is_ready()
                    {
                        return Poll::Ready(Wake::Tick);
                    }
                    Poll::Pending
                })
                .await
            };
            match w {
                Wake::Msg(Some(m)) => self.msg(m),
                Wake::Msg(None) | Wake::Cmd(None) => return,
                Wake::Cmd(Some(cmd)) => {
                    let at = self.ts.now();
                    self.input(&InputRef::Command { at, cmd });
                }
                Wake::Tick => {
                    let at = self.ts.now();
                    self.input(&InputRef::Tick { at });
                }
            }
            if let Flow::Stop = self.flush().await {
                return;
            }
        }
    }
}

#[derive(Debug)]
pub struct Links<K, X> {
    pub connect: K,
    pub fetch: X,
    pub retry: Span,
}

pub async fn run<A, C, K, F, X, T>(
    h: Handle,
    adapter: A,
    links: Links<K, X>,
    mut commands: PipeReader<Command>,
    events: PipeWriter<Event>,
    tap: T,
) -> A
where
    A: Adapter,
    C: Conn,
    K: FnMut(Chan) -> F + 'static,
    F: Future<Output = Result<C, String>> + 'static,
    X: Fetch,
    T: FnMut(&InputRef<'_>),
{
    let Links {
        connect,
        fetch,
        retry,
    } = links;
    let (tx, mut rx) = pipe(1024);
    let spare: Spare = Rc::default();
    let connect = Rc::new(RefCell::new(connect));
    let mut tasks: Vec<(Persistent<C, String>, Task<()>)> = Vec::new();
    for &chan in adapter.channels() {
        let mut config = Config::new(chan.to_string());
        config.retry_delay = Box::new(move || retry);
        let k = Rc::clone(&connect);
        let p: Persistent<C, String> = Persistent::new(
            &h,
            config,
            || async { Ok::<(), String>(()) },
            move |()| (k.borrow_mut())(chan),
        );
        let task = h.spawn(channel(p.clone(), chan, tx.clone(), Rc::clone(&spare)));
        tasks.push((p, task));
    }
    let mut sh = Shell {
        adapter,
        tap,
        h: h.clone(),
        fetch: Rc::new(fetch),
        tx,
        events,
        out: Out::default(),
        ts: h.time_source(),
        up: BTreeMap::new(),
        spare,
    };
    sh.serve(&mut rx, &mut commands).await;
    for (p, task) in tasks {
        p.close().await;
        task.await;
    }
    sh.adapter
}
