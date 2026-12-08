use std::collections::{BTreeMap, VecDeque};

use fixed::Rounding;

use crate::event::{Funds, Level, Pos};
use crate::id::{ExecId, InstrumentId, Symbol, TradeId, VenueOrderId};
use crate::model::{Amount, Instrument, Liquidity, OrderKind, Px, Qty, Side, Tif};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    Ack,
    Nack { code: i64, text: &'static str },
    Silent,
    Lose,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply<T> {
    Ok(T),
    Nack { code: i64, text: String },
    Silent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Voi(VenueOrderId),
    Label(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resting {
    pub voi: VenueOrderId,
    pub label: String,
    pub instrument: InstrumentId,
    pub side: Side,
    pub kind: OrderKind,
    pub tif: Tif,
    pub qty: Qty,
    pub filled: Qty,
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trade {
    pub voi: VenueOrderId,
    pub label: String,
    pub exec: ExecId,
    pub instrument: InstrumentId,
    pub side: Side,
    pub px: Px,
    pub qty: Qty,
    pub fee: Amount,
    pub liquidity: Liquidity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Fill(Trade),
    Closed {
        voi: VenueOrderId,
        label: String,
        expired: bool,
    },
    Book {
        instrument: InstrumentId,
        prev: u64,
        seq: u64,
        levels: Vec<Level>,
    },
    Trade {
        instrument: InstrumentId,
        id: TradeId,
        px: Px,
        qty: Qty,
        aggressor: Side,
    },
    Quote {
        instrument: InstrumentId,
        bid: Option<(Px, Qty)>,
        ask: Option<(Px, Qty)>,
    },
}

#[derive(Clone, Debug, Default)]
struct Book {
    seq: u64,
    levels: BTreeMap<(Side, Px), Qty>,
}

#[derive(Clone, Debug)]
pub struct Exchange {
    instruments: Vec<Instrument>,
    orders: BTreeMap<u64, Resting>,
    fills: Vec<Trade>,
    plans: VecDeque<Plan>,
    notes: Vec<Note>,
    books: BTreeMap<InstrumentId, Book>,
    positions: BTreeMap<InstrumentId, Pos>,
    funds: BTreeMap<Symbol, Funds>,
    next: u64,
    pub cancel_on_disconnect: bool,
}

fn nack<T>(code: i64, text: &str) -> Reply<T> {
    Reply::Nack {
        code,
        text: text.to_owned(),
    }
}

impl Exchange {
    pub fn new(instruments: Vec<Instrument>) -> Exchange {
        Exchange {
            instruments,
            orders: BTreeMap::new(),
            fills: Vec::new(),
            plans: VecDeque::new(),
            notes: Vec::new(),
            books: BTreeMap::new(),
            positions: BTreeMap::new(),
            funds: BTreeMap::new(),
            next: 0,
            cancel_on_disconnect: false,
        }
    }

    pub fn instruments(&self) -> &[Instrument] {
        &self.instruments
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub fn plan(&mut self, p: Plan) {
        self.plans.push_back(p);
    }

    fn next_plan(&mut self) -> Plan {
        self.plans.pop_front().unwrap_or(Plan::Ack)
    }

    fn find(&self, t: &Target) -> Option<u64> {
        self.orders
            .iter()
            .find(|(_, r)| match t {
                Target::Voi(v) => r.voi == *v,
                Target::Label(l) => !l.is_empty() && r.label == *l,
            })
            .map(|(k, _)| *k)
    }

    pub fn resting(&self, t: &Target) -> Option<&Resting> {
        self.find(t).map(|k| &self.orders[&k])
    }

    pub fn open(&self) -> impl Iterator<Item = &Resting> {
        self.orders.values().filter(|r| r.open)
    }

    pub fn fills(&self) -> &[Trade] {
        &self.fills
    }

    pub fn place(
        &mut self,
        label: &str,
        instrument: InstrumentId,
        side: Side,
        kind: OrderKind,
        tif: Tif,
        qty: Qty,
    ) -> Reply<VenueOrderId> {
        if !self.instruments.iter().any(|i| i.id == instrument) {
            return nack(10_004, "unknown_instrument");
        }
        let plan = self.next_plan();
        let silent = match plan {
            Plan::Nack { code, text } => return nack(code, text),
            Plan::Lose => return Reply::Silent,
            Plan::Silent => true,
            Plan::Ack => false,
        };
        let id = self.id();
        let voi = VenueOrderId::new(&format!("o{id}")).expect("short id");
        self.orders.insert(
            id,
            Resting {
                voi,
                label: label.to_owned(),
                instrument,
                side,
                kind,
                tif,
                qty,
                filled: Qty::default(),
                open: true,
            },
        );
        if tif != Tif::Gtc {
            self.close_order(id, true, true);
        }
        if silent {
            Reply::Silent
        } else {
            Reply::Ok(voi)
        }
    }

    pub fn amend(&mut self, t: &Target, px: Option<Px>, qty: Option<Qty>) -> Reply<Resting> {
        let plan = self.next_plan();
        let Some(k) = self.find(t).filter(|k| self.orders[k].open) else {
            return nack(11_044, "not_open_order");
        };
        let silent = match plan {
            Plan::Nack { code, text } => return nack(code, text),
            Plan::Lose => return Reply::Silent,
            Plan::Silent => true,
            Plan::Ack => false,
        };
        let r = self.orders.get_mut(&k).expect("found");
        if let (Some(p), OrderKind::Limit(_)) = (px, r.kind) {
            r.kind = OrderKind::Limit(p);
        }
        if let Some(q) = qty {
            r.qty = q;
        }
        let r = r.clone();
        if silent { Reply::Silent } else { Reply::Ok(r) }
    }

    pub fn cancel(&mut self, t: &Target) -> Reply<VenueOrderId> {
        let plan = self.next_plan();
        let Some(k) = self.find(t).filter(|k| self.orders[k].open) else {
            return nack(11_044, "not_open_order");
        };
        let silent = match plan {
            Plan::Nack { code, text } => return nack(code, text),
            Plan::Lose => return Reply::Silent,
            Plan::Silent => true,
            Plan::Ack => false,
        };
        self.close_order(k, false, false);
        let voi = self.orders[&k].voi;
        if silent {
            Reply::Silent
        } else {
            Reply::Ok(voi)
        }
    }

    pub fn cancel_all(&mut self, instrument: Option<InstrumentId>) -> Reply<usize> {
        let keys: Vec<u64> = self
            .orders
            .iter()
            .filter(|(_, r)| r.open && instrument.is_none_or(|i| r.instrument == i))
            .map(|(k, _)| *k)
            .collect();
        for k in &keys {
            self.close_order(*k, false, true);
        }
        Reply::Ok(keys.len())
    }

    fn close_order(&mut self, k: u64, expired: bool, notify: bool) {
        let r = self.orders.get_mut(&k).expect("order");
        r.open = false;
        if notify {
            let note = Note::Closed {
                voi: r.voi,
                label: r.label.clone(),
                expired,
            };
            self.notes.push(note);
        }
    }

    pub fn close(&mut self, t: &Target, expired: bool, notify: bool) -> bool {
        let Some(k) = self.find(t).filter(|k| self.orders[k].open) else {
            return false;
        };
        self.close_order(k, expired, notify);
        true
    }

    pub fn fill(&mut self, t: &Target, px: Px, qty: Qty, liquidity: Liquidity) -> bool {
        let Some(k) = self.find(t) else {
            return false;
        };
        let id = self.id();
        let r = self.orders.get_mut(&k).expect("order");
        r.filled += qty;
        if r.filled >= r.qty {
            r.open = false;
        }
        let trade = Trade {
            voi: r.voi,
            label: r.label.clone(),
            exec: ExecId::new(&format!("x{id}")).expect("short id"),
            instrument: r.instrument,
            side: r.side,
            px,
            qty,
            fee: Amount::default(),
            liquidity,
        };
        self.hold(trade.instrument, trade.side, px, qty);
        self.fills.push(trade.clone());
        self.notes.push(Note::Fill(trade));
        true
    }

    fn hold(&mut self, instrument: InstrumentId, side: Side, px: Px, qty: Qty) {
        let p = self.positions.get(&instrument).copied().unwrap_or(Pos {
            instrument,
            qty: Qty::default(),
            avg_px: px,
        });
        let delta = match side {
            Side::Buy => qty,
            Side::Sell => -qty,
        };
        let next = p.qty + delta;
        if next.is_zero() {
            self.positions.remove(&instrument);
            return;
        }
        let avg_px = if p.qty.is_zero() || p.qty.signum() != next.signum() {
            px
        } else if next.signum() == delta.signum() {
            let r = Rounding::Bankers;
            let held = p.qty.checked_abs().expect("qty").mul::<9, 9>(p.avg_px, r);
            let added = qty.mul::<9, 9>(px, r);
            held.zip(added)
                .and_then(|(a, b)| a.checked_add(b))
                .and_then(|c| c.div::<9, 9>(next.checked_abs().expect("qty"), r))
                .expect("mock position fits")
        } else {
            p.avg_px
        };
        self.positions.insert(
            instrument,
            Pos {
                instrument,
                qty: next,
                avg_px,
            },
        );
    }

    pub fn positions(&self) -> impl Iterator<Item = &Pos> {
        self.positions.values()
    }

    pub fn set_funds(&mut self, f: Funds) {
        self.funds.insert(f.asset, f);
    }

    pub fn funds(&self) -> impl Iterator<Item = &Funds> {
        self.funds.values()
    }

    pub fn redeliver_last_fill(&mut self) {
        if let Some(t) = self.fills.last().cloned() {
            self.notes.push(Note::Fill(t));
        }
    }

    pub fn place_foreign(
        &mut self,
        instrument: InstrumentId,
        side: Side,
        px: Px,
        qty: Qty,
    ) -> VenueOrderId {
        let id = self.id();
        let voi = VenueOrderId::new(&format!("o{id}")).expect("short id");
        self.orders.insert(
            id,
            Resting {
                voi,
                label: String::new(),
                instrument,
                side,
                kind: OrderKind::Limit(px),
                tif: Tif::Gtc,
                qty,
                filled: Qty::default(),
                open: true,
            },
        );
        voi
    }

    pub fn disconnect(&mut self) {
        self.notes.clear();
        if self.cancel_on_disconnect {
            for r in self.orders.values_mut() {
                r.open = false;
            }
        }
    }

    pub fn book_snapshot(&mut self, instrument: InstrumentId) -> (u64, Vec<Level>) {
        let b = self.books.entry(instrument).or_default();
        let levels = b
            .levels
            .iter()
            .map(|(&(side, px), &qty)| Level { side, px, qty })
            .collect();
        (b.seq, levels)
    }

    pub fn book(&mut self, instrument: InstrumentId, levels: Vec<Level>, notify: bool) {
        let b = self.books.entry(instrument).or_default();
        let prev = b.seq;
        b.seq += 1;
        for l in &levels {
            if l.qty.is_zero() {
                b.levels.remove(&(l.side, l.px));
            } else {
                b.levels.insert((l.side, l.px), l.qty);
            }
        }
        if notify {
            let seq = b.seq;
            self.notes.push(Note::Book {
                instrument,
                prev,
                seq,
                levels,
            });
        }
    }

    pub fn trade(&mut self, instrument: InstrumentId, px: Px, qty: Qty, aggressor: Side) {
        let id = self.id();
        self.notes.push(Note::Trade {
            instrument,
            id: TradeId::new(&format!("t{id}")).expect("short id"),
            px,
            qty,
            aggressor,
        });
    }

    pub fn quote(
        &mut self,
        instrument: InstrumentId,
        bid: Option<(Px, Qty)>,
        ask: Option<(Px, Qty)>,
    ) {
        self.notes.push(Note::Quote {
            instrument,
            bid,
            ask,
        });
    }

    pub fn take_notes(&mut self, out: &mut Vec<Note>) {
        out.append(&mut self.notes);
    }
}
