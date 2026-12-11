use std::fmt;

use bin_prot::BinIo;
use fixed::{Fixed, Rounding};
use time_ns::Time;

use crate::id::{ClientOrderId, InstrumentId, Sep, Symbol};

pub type Px = Fixed<9>;
pub type Qty = Fixed<9>;
pub type Amount = Fixed<9>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, BinIo)]
pub enum Side {
    Buy,
    Sell,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Side::Buy => "buy",
            Side::Sell => "sell",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub enum Basis {
    Last,
    Mark,
    Index,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub enum Then {
    Market,
    Within(Px),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub enum Gap {
    Amount(Px),
    Fraction(Fixed<9>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub enum OrderKind {
    Limit(Px),
    Market,
    Stop {
        trigger: Px,
        on: Basis,
        then: Then,
    },
    Trail {
        gap: Gap,
        step: Px,
        on: Basis,
        then: Then,
    },
}

impl OrderKind {
    pub const fn held(self) -> bool {
        match self {
            OrderKind::Limit(_) | OrderKind::Market => false,
            OrderKind::Stop { .. } | OrderKind::Trail { .. } => true,
        }
    }

    #[must_use]
    pub const fn amended(self, px: Px) -> OrderKind {
        match self {
            OrderKind::Limit(_) | OrderKind::Market => OrderKind::Limit(px),
            OrderKind::Stop { on, then, .. } => OrderKind::Stop {
                trigger: px,
                on,
                then,
            },
            OrderKind::Trail { .. } => self,
        }
    }

    pub fn fired(self, side: Side, trigger: Px) -> Option<OrderKind> {
        let then = match self {
            OrderKind::Limit(_) | OrderKind::Market => return None,
            OrderKind::Stop { then, .. } | OrderKind::Trail { then, .. } => then,
        };
        match (then, side) {
            (Then::Market, _) => Some(OrderKind::Market),
            (Then::Within(d), Side::Sell) => trigger.checked_sub(d).map(OrderKind::Limit),
            (Then::Within(d), Side::Buy) => trigger.checked_add(d).map(OrderKind::Limit),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub enum Tif {
    Gtc,
    Ioc,
    Fok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub struct Order {
    pub coid: ClientOrderId,
    pub instrument: InstrumentId,
    pub side: Side,
    pub qty: Qty,
    pub kind: OrderKind,
    pub tif: Tif,
    pub post_only: bool,
    pub reduce_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub enum Liquidity {
    Maker,
    Taker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    Call,
    Put,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstrumentKind {
    Spot,
    Future,
    Perp,
    Option { strike: Px, right: Right },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Linear(Amount),
    Inverse(Amount),
}

impl Value {
    pub fn value(self, qty: Qty, px: Px) -> Option<Amount> {
        let r = Rounding::Bankers;
        match self {
            Value::Linear(k) => qty.mul::<9, 9>(k, r)?.mul(px, r),
            Value::Inverse(k) => qty.mul::<9, 9>(k, r)?.div::<9, 9>(px, r)?.checked_neg(),
        }
    }

    pub fn price(self, qty: Qty, amount: Amount) -> Option<Px> {
        let r = Rounding::Bankers;
        let size = match self {
            Value::Linear(k) | Value::Inverse(k) => qty.mul::<9, 9>(k, r)?,
        };
        match self {
            Value::Linear(_) => amount.div::<9, 9>(size, r),
            Value::Inverse(_) => size.div::<9, 9>(amount, r)?.checked_neg(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Margin {
    Premium,
    Variation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instrument {
    pub id: InstrumentId,
    pub kind: InstrumentKind,
    pub tick: Px,
    pub lot: Qty,
    pub min_qty: Qty,
    pub value: Value,
    pub margin: Margin,
    pub base: Symbol,
    pub quote: Symbol,
    pub settle: Symbol,
    pub expiry: Option<Time>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, BinIo)]
pub enum Stream {
    Quotes,
    Trades,
    Book { depth: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, BinIo)]
pub struct SubKey {
    pub instrument: InstrumentId,
    pub stream: Stream,
}

// Amend qty is the new total, filled part included.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BinIo)]
pub enum Command {
    Submit(Order),
    Amend {
        coid: ClientOrderId,
        px: Option<Px>,
        qty: Option<Qty>,
    },
    Cancel {
        coid: ClientOrderId,
    },
    CancelAll {
        instrument: Option<InstrumentId>,
    },
    Subscribe(SubKey),
    Unsubscribe(SubKey),
    Snapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kinds {
    pub market: bool,
    pub ioc: bool,
    pub fok: bool,
    pub stop: bool,
    pub trail: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flags {
    pub post_only: bool,
    pub reduce_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Amend {
    InPlace,
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Address {
    VenueIdOnly,
    ClientId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub kinds: Kinds,
    pub flags: Flags,
    pub amend: Amend,
    pub address: Address,
    pub cancel_all: bool,
    pub sep: Sep,
}
