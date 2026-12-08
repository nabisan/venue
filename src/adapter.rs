use std::ops::Range;

use bin_prot::{BinIo, BinRead, BinShape, BinWrite, Bytes, Full, ReadError, Reader, Shape, Writer};
use time_ns::Time;

use crate::event::{Event, Why};
use crate::model::{Caps, Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Chan(pub u8);

impl std::fmt::Display for Chan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "chan {}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame<'a> {
    Text(&'a str),
    Binary(&'a [u8]),
}

impl<'a> Frame<'a> {
    pub fn bytes(&self) -> &'a [u8] {
        match self {
            Frame::Text(s) => s.as_bytes(),
            Frame::Binary(b) => b,
        }
    }
}

#[derive(Debug, Default)]
pub struct Frames {
    text: String,
    bin: Vec<u8>,
    index: Vec<(Chan, bool, Range<usize>)>,
}

impl Frames {
    pub fn text(&mut self, chan: Chan, write: impl FnOnce(&mut String)) {
        let start = self.text.len();
        write(&mut self.text);
        self.index.push((chan, true, start..self.text.len()));
    }

    pub fn binary(&mut self, chan: Chan, write: impl FnOnce(&mut Vec<u8>)) {
        let start = self.bin.len();
        write(&mut self.bin);
        self.index.push((chan, false, start..self.bin.len()));
    }

    pub fn push(&mut self, chan: Chan, f: Frame<'_>) {
        match f {
            Frame::Text(s) => self.text(chan, |b| b.push_str(s)),
            Frame::Binary(s) => self.binary(chan, |b| b.extend_from_slice(s)),
        }
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn get(&self, i: usize) -> (Chan, Frame<'_>) {
        let (chan, text, r) = &self.index[i];
        let f = if *text {
            Frame::Text(&self.text[r.clone()])
        } else {
            Frame::Binary(&self.bin[r.clone()])
        };
        (*chan, f)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Chan, Frame<'_>)> {
        (0..self.len()).map(|i| self.get(i))
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.bin.clear();
        self.index.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub method: Method,
    pub target: String,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply<'a> {
    Response { status: u16, body: &'a [u8] },
    Lost { sent: bool },
    Timeout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Response { status: u16, body: Vec<u8> },
    Lost { sent: bool },
    Timeout,
}

impl Answer {
    pub fn reply(&self) -> Reply<'_> {
        match self {
            Answer::Response { status, body } => Reply::Response {
                status: *status,
                body,
            },
            Answer::Lost { sent } => Reply::Lost { sent: *sent },
            Answer::Timeout => Reply::Timeout,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Close {
    Chan(Chan, Why),
    All(Why),
}

#[derive(Debug, Default)]
pub struct Out {
    pub frames: Frames,
    pub requests: Vec<Request>,
    pub events: Vec<Event>,
    pub close: Vec<Close>,
}

impl Out {
    pub fn emit(&mut self, e: Event) {
        self.events.push(e);
    }

    pub fn request(&mut self, r: Request) {
        self.requests.push(r);
    }

    pub fn close(&mut self, chan: Chan, why: Why) {
        self.close.push(Close::Chan(chan, why));
    }

    pub fn close_all(&mut self, why: Why) {
        self.close.push(Close::All(why));
    }

    pub fn clear(&mut self) {
        self.frames.clear();
        self.requests.clear();
        self.events.clear();
        self.close.clear();
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BinIo)]
pub enum Link {
    Up,
    Down { why: String },
}

pub trait Adapter {
    fn caps(&self) -> Caps;
    fn channels(&self) -> &[Chan];
    fn command(&mut self, now: Time, cmd: Command, out: &mut Out);
    fn frame(&mut self, now: Time, chan: Chan, f: Frame<'_>, out: &mut Out);
    fn link(&mut self, now: Time, chan: Chan, link: &Link, out: &mut Out);
    fn reply(&mut self, now: Time, id: u64, reply: Reply<'_>, out: &mut Out);
    fn tick(&mut self, now: Time, out: &mut Out);
    fn deadline(&self) -> Option<Time>;

    fn input(&mut self, i: &InputRef<'_>, out: &mut Out) {
        match i {
            InputRef::Command { at, cmd } => self.command(*at, *cmd, out),
            InputRef::Frame { at, chan, frame } => self.frame(*at, *chan, *frame, out),
            InputRef::Link { at, chan, link } => self.link(*at, *chan, link, out),
            InputRef::Reply { at, id, reply } => self.reply(*at, *id, *reply, out),
            InputRef::Tick { at } => self.tick(*at, out),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputRef<'a> {
    Command {
        at: Time,
        cmd: Command,
    },
    Frame {
        at: Time,
        chan: Chan,
        frame: Frame<'a>,
    },
    Link {
        at: Time,
        chan: Chan,
        link: Link,
    },
    Reply {
        at: Time,
        id: u64,
        reply: Reply<'a>,
    },
    Tick {
        at: Time,
    },
}

impl InputRef<'_> {
    pub fn at(&self) -> Time {
        match self {
            InputRef::Command { at, .. }
            | InputRef::Frame { at, .. }
            | InputRef::Link { at, .. }
            | InputRef::Reply { at, .. }
            | InputRef::Tick { at } => *at,
        }
    }
}

#[derive(BinIo)]
enum WireReply<'a> {
    Response { status: u16, body: Bytes<'a> },
    Lost { sent: bool },
    Timeout,
}

#[derive(BinIo)]
enum Wire<'a> {
    Command {
        at: i64,
        cmd: Command,
    },
    Frame {
        at: i64,
        chan: u8,
        text: bool,
        bytes: Bytes<'a>,
    },
    Link {
        at: i64,
        chan: u8,
        link: Link,
    },
    Reply {
        at: i64,
        id: u64,
        reply: WireReply<'a>,
    },
    Tick {
        at: i64,
    },
}

impl<'a> InputRef<'a> {
    fn wire(&self) -> Wire<'a> {
        match self {
            InputRef::Command { at, cmd } => Wire::Command {
                at: at.unix_ns(),
                cmd: *cmd,
            },
            InputRef::Frame { at, chan, frame } => Wire::Frame {
                at: at.unix_ns(),
                chan: chan.0,
                text: matches!(frame, Frame::Text(_)),
                bytes: Bytes(frame.bytes()),
            },
            InputRef::Link { at, chan, link } => Wire::Link {
                at: at.unix_ns(),
                chan: chan.0,
                link: link.clone(),
            },
            InputRef::Reply { at, id, reply } => Wire::Reply {
                at: at.unix_ns(),
                id: *id,
                reply: match reply {
                    Reply::Response { status, body } => WireReply::Response {
                        status: *status,
                        body: Bytes(body),
                    },
                    Reply::Lost { sent } => WireReply::Lost { sent: *sent },
                    Reply::Timeout => WireReply::Timeout,
                },
            },
            InputRef::Tick { at } => Wire::Tick { at: at.unix_ns() },
        }
    }
}

impl BinWrite for InputRef<'_> {
    fn size(&self) -> usize {
        self.wire().size()
    }

    fn write(&self, w: &mut Writer<'_>) -> Result<(), Full> {
        self.wire().write(w)
    }
}

impl<'de> BinRead<'de> for InputRef<'de> {
    fn read(r: &mut Reader<'de>) -> Result<InputRef<'de>, ReadError> {
        Ok(match Wire::read(r)? {
            Wire::Command { at, cmd } => InputRef::Command {
                at: Time::from_unix_ns(at),
                cmd,
            },
            Wire::Frame {
                at,
                chan,
                text,
                bytes,
            } => InputRef::Frame {
                at: Time::from_unix_ns(at),
                chan: Chan(chan),
                frame: if text {
                    Frame::Text(std::str::from_utf8(bytes.0).map_err(|_| ReadError::Utf8)?)
                } else {
                    Frame::Binary(bytes.0)
                },
            },
            Wire::Link { at, chan, link } => InputRef::Link {
                at: Time::from_unix_ns(at),
                chan: Chan(chan),
                link,
            },
            Wire::Reply { at, id, reply } => InputRef::Reply {
                at: Time::from_unix_ns(at),
                id,
                reply: match reply {
                    WireReply::Response { status, body } => Reply::Response {
                        status,
                        body: body.0,
                    },
                    WireReply::Lost { sent } => Reply::Lost { sent },
                    WireReply::Timeout => Reply::Timeout,
                },
            },
            Wire::Tick { at } => InputRef::Tick {
                at: Time::from_unix_ns(at),
            },
        })
    }
}

impl BinShape for InputRef<'_> {
    fn shape() -> Shape {
        Wire::shape()
    }
}

pub fn replay<'a, A: Adapter>(
    adapter: &mut A,
    inputs: impl IntoIterator<Item = InputRef<'a>>,
    out: &mut Out,
) {
    for i in inputs {
        adapter.input(&i, out);
    }
}
