use std::fmt;

use time_ns::Time;

use crate::id::{ClientOrderId, ExecId, InstrumentId, Symbol, Text, TradeId, VenueOrderId};
use crate::model::{Amount, Instrument, Liquidity, OrderKind, Px, Qty, Side, SubKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ts {
    pub venue: Option<Time>,
    pub recv: Time,
}

impl Ts {
    pub const fn local(now: Time) -> Ts {
        Ts {
            venue: None,
            recv: now,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Order(OrderEvent),
    Market(MarketEvent),
    Session(SessionEvent),
    Report(Report),
    Instrument(Instrument),
    Account(AccountEvent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountEvent {
    Funding {
        id: Text,
        instrument: InstrumentId,
        amount: Amount,
        asset: Symbol,
        ts: Ts,
    },
    Settlement {
        id: Text,
        asset: Symbol,
        prices: Vec<(InstrumentId, Px)>,
        ts: Ts,
    },
    Delivery {
        id: Text,
        instrument: InstrumentId,
        px: Px,
        fee: Amount,
        fee_asset: Symbol,
        ts: Ts,
    },
    Transfer {
        id: Text,
        asset: Symbol,
        amount: Amount,
        ts: Ts,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderEvent {
    Accepted {
        coid: ClientOrderId,
        voi: Option<VenueOrderId>,
        ts: Ts,
    },
    Rejected {
        coid: ClientOrderId,
        reason: Reject,
        ts: Ts,
    },
    Unknown {
        coid: ClientOrderId,
        ts: Ts,
    },
    Filled {
        coid: ClientOrderId,
        fill: Fill,
        leaves: Qty,
    },
    Amended {
        coid: ClientOrderId,
        px: Px,
        qty: Qty,
        ts: Ts,
    },
    AmendRejected {
        coid: ClientOrderId,
        reason: Reject,
        ts: Ts,
    },
    Canceled {
        coid: ClientOrderId,
        ts: Ts,
    },
    Expired {
        coid: ClientOrderId,
        ts: Ts,
    },
    CancelRejected {
        coid: ClientOrderId,
        reason: Reject,
        ts: Ts,
    },
    Triggered {
        coid: ClientOrderId,
        trigger: Px,
        ts: Ts,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
    pub instrument: InstrumentId,
    pub side: Side,
    pub voi: Option<VenueOrderId>,
    pub exec: ExecId,
    pub px: Px,
    pub qty: Qty,
    pub fee: Amount,
    pub fee_asset: Symbol,
    pub liquidity: Liquidity,
    pub ts: Ts,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reject {
    Venue { code: i64, text: String },
    Denied(Deny),
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deny {
    NotReady,
    Duplicate,
    Unsupported,
    UnknownInstrument,
    UnknownOrder,
    NotLive,
    Pending,
    BadQty,
    BadPx,
    NoChange,
    Budget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarketEvent {
    Quote {
        instrument: InstrumentId,
        bid: Option<(Px, Qty)>,
        ask: Option<(Px, Qty)>,
        ts: Ts,
    },
    Trade {
        instrument: InstrumentId,
        id: TradeId,
        px: Px,
        qty: Qty,
        aggressor: Option<Side>,
        ts: Ts,
    },
    Book {
        instrument: InstrumentId,
        seq: u64,
        snapshot: bool,
        levels: Vec<Level>,
        ts: Ts,
    },
    Gap {
        key: SubKey,
        ts: Ts,
    },
}

// qty zero removes the level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub side: Side,
    pub px: Px,
    pub qty: Qty,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    Up { ts: Ts },
    Down { why: Why, ts: Ts },
    Syncing { ts: Ts },
    Ready { ts: Ts },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    pub coid: Option<ClientOrderId>,
    pub voi: VenueOrderId,
    pub instrument: InstrumentId,
    pub side: Side,
    pub kind: OrderKind,
    pub qty: Qty,
    pub filled: Qty,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Report {
    Adopted(Open),
    Foreign(Open),
    ForeignFill(Fill),
    FillGap {
        coid: ClientOrderId,
        venue: Qty,
        ours: Qty,
    },
    Snapshot(Snapshot),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub id: u64,
    pub ts: Ts,
    pub positions: Vec<Pos>,
    pub balances: Vec<Funds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    pub instrument: InstrumentId,
    pub qty: Qty,
    pub avg_px: Px,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Funds {
    pub asset: Symbol,
    pub cash: Amount,
    pub unsettled: Amount,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    Link(String),
    Heartbeat,
    Fault(Fault),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Unparseable,
    Precision,
    Overfill(ClientOrderId),
    VoiChanged(ClientOrderId),
    Protocol(&'static str),
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Why::Link(s) => write!(f, "link: {s}"),
            Why::Heartbeat => f.write_str("heartbeat"),
            Why::Fault(x) => write!(f, "fault: {x}"),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Unparseable => f.write_str("unparseable frame"),
            Fault::Precision => f.write_str("more decimals than Fixed<9>"),
            Fault::Overfill(c) => write!(f, "overfill {c}"),
            Fault::VoiChanged(c) => write!(f, "venue order id changed {c}"),
            Fault::Protocol(s) => write!(f, "protocol: {s}"),
        }
    }
}
