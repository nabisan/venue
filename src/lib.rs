//! Common venue model, adapter contract, order rules and the shell.

#![forbid(unsafe_code)]

pub mod adapter;
pub mod book;
pub mod budget;
pub mod event;
pub mod id;
#[cfg(feature = "suite")]
pub mod mock;
pub mod model;
pub mod orders;
pub mod session;
pub mod shell;
#[cfg(feature = "suite")]
pub mod suite;

pub use adapter::{
    Adapter, Answer, Chan, Close, Frame, Frames, InputRef, Link, Method, Out, Reply, Request,
    replay,
};
pub use event::{
    AccountEvent, Deny, Event, Fault, Fill, Funds, Level, MarketEvent, Open, OrderEvent, Pos,
    Reject, Report, SessionEvent, Snapshot, Ts, Why,
};
pub use id::{
    ClientOrderId, ExecId, InstrumentId, Sep, Symbol, Tag, Text, TradeId, VenueId, VenueOrderId,
};
pub use model::{
    Address, Amend, Amount, Basis, Caps, Command, Flags, Gap, Instrument, InstrumentKind, Kinds,
    Liquidity, Margin, Order, OrderKind, Px, Qty, Right, Side, Stream, SubKey, Then, Tif, Value,
};
