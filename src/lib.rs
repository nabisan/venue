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

pub use adapter::{Adapter, Frame, Frames, InputRef, Link, Out, replay};
pub use event::{
    AccountEvent, Deny, Event, Fault, Fill, Funds, Level, MarketEvent, Open, OrderEvent, Pos,
    Reject, Report, SessionEvent, Snapshot, Ts, Why,
};
pub use id::{
    ClientOrderId, ExecId, InstrumentId, Symbol, Tag, Text, TradeId, VenueId, VenueOrderId,
};
pub use model::{
    Address, Amend, Amount, Caps, Command, Flags, Instrument, InstrumentKind, Kinds, Liquidity,
    Margin, Order, OrderKind, Px, Qty, Right, Side, Stream, SubKey, Tif, Value,
};
