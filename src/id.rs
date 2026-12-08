use std::cmp::Ordering;
use std::fmt::{self, Write as _};

use bin_prot::{BinIo, BinRead, BinShape, BinWrite, Full, ReadError, Reader, Shape, Writer};

pub const TEXT_MAX: usize = 31;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Text {
    len: u8,
    buf: [u8; TEXT_MAX],
}

impl Text {
    pub fn new(s: &str) -> Option<Text> {
        let len = u8::try_from(s.len())
            .ok()
            .filter(|&n| usize::from(n) <= TEXT_MAX)?;
        let mut buf = [0; TEXT_MAX];
        buf[..s.len()].copy_from_slice(s.as_bytes());
        Some(Text { len, buf })
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.as_bytes()).expect("utf-8 by construction")
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buf[..usize::from(self.len)]
    }
}

impl Ord for Text {
    fn cmp(&self, other: &Text) -> Ordering {
        self.as_bytes().cmp(other.as_bytes())
    }
}

impl PartialOrd for Text {
    fn partial_cmp(&self, other: &Text) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl BinWrite for Text {
    fn size(&self) -> usize {
        self.as_str().size()
    }

    fn write(&self, w: &mut Writer<'_>) -> Result<(), Full> {
        self.as_str().write(w)
    }
}

impl BinRead<'_> for Text {
    fn read(r: &mut Reader<'_>) -> Result<Text, ReadError> {
        let s = <&str>::read(r)?;
        Text::new(s).ok_or(ReadError::Depth {
            ty: "venue::Text",
            max: TEXT_MAX,
        })
    }
}

impl BinShape for Text {
    fn shape() -> Shape {
        String::shape()
    }
}

macro_rules! text_id {
    ($($name:ident)*) => {$(
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub Text);

        impl $name {
            pub fn new(s: &str) -> Option<$name> {
                Text::new(s).map($name)
            }

            pub fn as_str(&self) -> &str {
                self.0.as_str()
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(&self.0, f)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl BinWrite for $name {
            fn size(&self) -> usize {
                self.0.size()
            }

            fn write(&self, w: &mut Writer<'_>) -> Result<(), Full> {
                self.0.write(w)
            }
        }

        impl BinRead<'_> for $name {
            fn read(r: &mut Reader<'_>) -> Result<$name, ReadError> {
                Text::read(r).map($name)
            }
        }

        impl BinShape for $name {
            fn shape() -> Shape {
                Text::shape()
            }
        }
    )*};
}

text_id!(VenueOrderId ExecId TradeId Symbol);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, BinIo)]
pub struct ClientOrderId(pub u64);

impl fmt::Display for ClientOrderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "c{}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, BinIo)]
pub struct VenueId(pub u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, BinIo)]
pub struct InstrumentId {
    pub venue: VenueId,
    pub symbol: Symbol,
}

impl fmt::Display for InstrumentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.symbol.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sep {
    Dot,
    Dash,
}

impl Sep {
    pub fn as_char(self) -> char {
        match self {
            Sep::Dot => '.',
            Sep::Dash => '-',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tag(Text);

pub const TAG_MAX: usize = 8;

impl Tag {
    pub fn new(s: &str) -> Option<Tag> {
        let ok = !s.is_empty()
            && s.len() <= TAG_MAX
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if ok { Text::new(s).map(Tag) } else { None }
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn label(&self, sep: Sep, coid: ClientOrderId, out: &mut String) {
        write!(out, "{}{}{}", self.as_str(), sep.as_char(), coid.0).expect("String write");
    }

    pub fn parse(&self, sep: Sep, label: &str) -> Option<ClientOrderId> {
        let n = label
            .strip_prefix(self.as_str())?
            .strip_prefix(sep.as_char())?;
        let canonical = n == "0" || (!n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit()));
        if canonical {
            n.parse().ok().map(ClientOrderId)
        } else {
            None
        }
    }
}
