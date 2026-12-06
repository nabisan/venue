use std::future::{Future, poll_fn};
use std::mem;
use std::pin::pin;
use std::task::Poll;

use async_kernel::{Handle, PipeReader, PipeWriter, TimeSource};
use persistent_connection::{Closable, Config, Persistent};
use time_ns::Span;

use crate::adapter::{Adapter, Frame, InputRef, Link, Out};
use crate::event::Event;
use crate::model::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Binary,
}

pub trait Conn: Closable {
    fn recv(&self, buf: Vec<u8>) -> impl Future<Output = (Vec<u8>, Option<Kind>)> + 'static;
    fn send(&self, f: Frame<'_>) -> impl Future<Output = Result<(), String>>;
}

enum Wake<C> {
    Conn(Option<C>),
    Recv((Vec<u8>, Option<Kind>)),
    Cmd(Option<Command>),
    Tick,
}

enum Flow {
    Go,
    Close(String),
    Stop,
}

struct Shell<A, T> {
    adapter: A,
    tap: T,
    events: PipeWriter<Event>,
    out: Out,
    ts: TimeSource,
}

impl<A: Adapter, T: FnMut(&InputRef<'_>)> Shell<A, T> {
    fn input(&mut self, i: &InputRef<'_>) {
        (self.tap)(i);
        self.adapter.input(i, &mut self.out);
    }

    async fn flush<C: Conn>(&mut self, conn: Option<&C>) -> Flow {
        let mut flow = Flow::Go;
        if let Some(c) = conn {
            for i in 0..self.out.frames.len() {
                if let Err(e) = c.send(self.out.frames.get(i)).await {
                    flow = Flow::Close(e);
                    break;
                }
            }
        }
        for e in self.out.events.drain(..) {
            if self.events.write(e).is_err() {
                flow = Flow::Stop;
            }
        }
        if let (Flow::Go, Some(why)) = (&flow, self.out.close.take()) {
            flow = Flow::Close(why.to_string());
        }
        self.out.clear();
        flow
    }

    fn command(&mut self, cmd: Command) {
        let at = self.ts.now();
        self.input(&InputRef::Command { at, cmd });
    }

    fn tick(&mut self) {
        let at = self.ts.now();
        self.input(&InputRef::Tick { at });
    }

    fn link(&mut self, link: Link) {
        let at = self.ts.now();
        self.input(&InputRef::Link { at, link });
    }

    async fn disconnected<C: Conn>(
        &mut self,
        p: &Persistent<C, String>,
        commands: &mut PipeReader<Command>,
    ) -> Option<C> {
        loop {
            let deadline = self.adapter.deadline();
            let w = {
                let mut connected = pin!(p.connected());
                let mut cmd = pin!(commands.read());
                let mut sleep = pin!(deadline.map(|d| self.ts.at(d)));
                poll_fn(|cx| {
                    if let Poll::Ready(c) = connected.as_mut().poll(cx) {
                        return Poll::Ready(Wake::Conn(c));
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
                Wake::Conn(c) => return c,
                Wake::Cmd(None) => return None,
                Wake::Cmd(Some(c)) => self.command(c),
                Wake::Tick => self.tick(),
                Wake::Recv(_) => unreachable!("no connection"),
            }
            if let Flow::Stop = self.flush::<C>(None).await {
                return None;
            }
        }
    }

    async fn connected<C: Conn>(
        &mut self,
        conn: &C,
        commands: &mut PipeReader<Command>,
        buf: &mut Vec<u8>,
    ) -> Flow {
        self.link(Link::Up);
        let mut flow = self.flush(Some(conn)).await;
        let mut recv = pin!(conn.recv(mem::take(buf)));
        while let Flow::Go = flow {
            let deadline = self.adapter.deadline();
            let w = {
                let mut cmd = pin!(commands.read());
                let mut sleep = pin!(deadline.map(|d| self.ts.at(d)));
                poll_fn(|cx| {
                    if let Poll::Ready(r) = recv.as_mut().poll(cx) {
                        return Poll::Ready(Wake::<C>::Recv(r));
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
                Wake::Recv((b, None)) => {
                    *buf = b;
                    return Flow::Close("closed by peer".to_owned());
                }
                Wake::Recv((b, Some(kind))) => {
                    let at = self.ts.now();
                    let frame = match kind {
                        Kind::Binary => Some(Frame::Binary(&b)),
                        Kind::Text => std::str::from_utf8(&b).ok().map(Frame::Text),
                    };
                    let Some(frame) = frame else {
                        *buf = b;
                        return Flow::Close("text frame is not utf-8".to_owned());
                    };
                    self.input(&InputRef::Frame { at, frame });
                    recv.set(conn.recv(b));
                }
                Wake::Cmd(Some(c)) => self.command(c),
                Wake::Cmd(None) => return Flow::Stop,
                Wake::Tick => self.tick(),
                Wake::Conn(_) => unreachable!("connected"),
            }
            flow = self.flush(Some(conn)).await;
        }
        flow
    }
}

pub async fn run<A, C, K, F, T>(
    h: Handle,
    adapter: A,
    connect: K,
    retry: Span,
    mut commands: PipeReader<Command>,
    events: PipeWriter<Event>,
    tap: T,
) -> A
where
    A: Adapter,
    C: Conn,
    K: FnMut() -> F + 'static,
    F: Future<Output = Result<C, String>> + 'static,
    T: FnMut(&InputRef<'_>),
{
    let mut config = Config::new("venue");
    config.retry_delay = Box::new(move || retry);
    let mut connect = connect;
    let p: Persistent<C, String> = Persistent::new(
        &h,
        config,
        || async { Ok::<(), String>(()) },
        move |()| connect(),
    );
    let mut sh = Shell {
        adapter,
        tap,
        events,
        out: Out::default(),
        ts: h.time_source(),
    };
    let mut buf = Vec::new();
    while let Some(conn) = sh.disconnected(&p, &mut commands).await {
        let flow = sh.connected(&conn, &mut commands, &mut buf).await;
        conn.close().await;
        let Flow::Close(why) = flow else { break };
        sh.link(Link::Down { why });
        if let Flow::Stop = sh.flush::<C>(None).await {
            break;
        }
    }
    p.close().await;
    sh.adapter
}
