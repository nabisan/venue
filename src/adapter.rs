use std::ops::Range;

use bin_prot::{BinIo, BinRead, BinShape, BinWrite, Bytes, Full, ReadError, Reader, Shape, Writer};
use time_ns::Time;

use crate::event::{Event, Why};
use crate::model::{Caps, Command};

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
    index: Vec<(bool, Range<usize>)>,
}

impl Frames {
    pub fn text(&mut self, write: impl FnOnce(&mut String)) {
        let start = self.text.len();
        write(&mut self.text);
        self.index.push((true, start..self.text.len()));
    }

    pub fn binary(&mut self, write: impl FnOnce(&mut Vec<u8>)) {
        let start = self.bin.len();
        write(&mut self.bin);
        self.index.push((false, start..self.bin.len()));
    }

    pub fn push(&mut self, f: Frame<'_>) {
        match f {
            Frame::Text(s) => self.text(|b| b.push_str(s)),
            Frame::Binary(s) => self.binary(|b| b.extend_from_slice(s)),
        }
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn get(&self, i: usize) -> Frame<'_> {
        let (text, r) = &self.index[i];
        if *text {
            Frame::Text(&self.text[r.clone()])
        } else {
            Frame::Binary(&self.bin[r.clone()])
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = Frame<'_>> {
        (0..self.len()).map(|i| self.get(i))
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.bin.clear();
        self.index.clear();
    }
}

#[derive(Debug, Default)]
pub struct Out {
    pub frames: Frames,
    pub events: Vec<Event>,
    pub close: Option<Why>,
}

impl Out {
    pub fn emit(&mut self, e: Event) {
        self.events.push(e);
    }

    pub fn close(&mut self, why: Why) {
        if self.close.is_none() {
            self.close = Some(why);
        }
    }

    pub fn clear(&mut self) {
        self.frames.clear();
        self.events.clear();
        self.close = None;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BinIo)]
pub enum Link {
    Up,
    Down { why: String },
}

pub trait Adapter {
    fn caps(&self) -> Caps;
    fn command(&mut self, now: Time, cmd: Command, out: &mut Out);
    fn frame(&mut self, now: Time, f: Frame<'_>, out: &mut Out);
    fn link(&mut self, now: Time, link: &Link, out: &mut Out);
    fn tick(&mut self, now: Time, out: &mut Out);
    fn deadline(&self) -> Option<Time>;

    fn input(&mut self, i: &InputRef<'_>, out: &mut Out) {
        match i {
            InputRef::Command { at, cmd } => self.command(*at, *cmd, out),
            InputRef::Frame { at, frame } => self.frame(*at, *frame, out),
            InputRef::Link { at, link } => self.link(*at, link, out),
            InputRef::Tick { at } => self.tick(*at, out),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputRef<'a> {
    Command { at: Time, cmd: Command },
    Frame { at: Time, frame: Frame<'a> },
    Link { at: Time, link: Link },
    Tick { at: Time },
}

impl InputRef<'_> {
    pub fn at(&self) -> Time {
        match self {
            InputRef::Command { at, .. }
            | InputRef::Frame { at, .. }
            | InputRef::Link { at, .. }
            | InputRef::Tick { at } => *at,
        }
    }
}

#[derive(BinIo)]
enum Wire<'a> {
    Command {
        at: i64,
        cmd: Command,
    },
    Frame {
        at: i64,
        text: bool,
        bytes: Bytes<'a>,
    },
    Link {
        at: i64,
        link: Link,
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
            InputRef::Frame { at, frame } => Wire::Frame {
                at: at.unix_ns(),
                text: matches!(frame, Frame::Text(_)),
                bytes: Bytes(frame.bytes()),
            },
            InputRef::Link { at, link } => Wire::Link {
                at: at.unix_ns(),
                link: link.clone(),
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
            Wire::Frame { at, text, bytes } => InputRef::Frame {
                at: Time::from_unix_ns(at),
                frame: if text {
                    Frame::Text(std::str::from_utf8(bytes.0).map_err(|_| ReadError::Utf8)?)
                } else {
                    Frame::Binary(bytes.0)
                },
            },
            Wire::Link { at, link } => InputRef::Link {
                at: Time::from_unix_ns(at),
                link,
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
