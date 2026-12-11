use std::collections::BTreeSet;
use std::fmt::Write as _;

use fixed::Fixed;
use time_ns::Time;
use venue::mock::{Exchange, Note, Reply, Resting, Target, Trade};
use venue::suite::{Bad, Sim, VENUE};
use venue::{
    Answer, Chan, Frame, Frames, InstrumentId, Level, Liquidity, OrderKind, Px, Request, Side,
    Symbol, Tif,
};

use crate::adapter::CHAN;

#[derive(Debug, Default)]
pub(crate) struct LineSim {
    subs: BTreeSet<(InstrumentId, char)>,
}

fn side(s: Side) -> char {
    match s {
        Side::Buy => 'b',
        Side::Sell => 's',
    }
}

fn parse_side(s: &str) -> Side {
    if s == "b" { Side::Buy } else { Side::Sell }
}

fn instrument(s: &str) -> InstrumentId {
    InstrumentId {
        venue: VENUE,
        symbol: Symbol::new(s).expect("symbol"),
    }
}

fn label(l: &str) -> &str {
    if l.is_empty() { "-" } else { l }
}

fn levels(b: &mut String, ls: &[Level]) {
    for l in ls {
        write!(b, " {} {} {}", side(l.side), l.px, l.qty).expect("String write");
    }
}

fn reply<T>(out: &mut Frames, r: u64, x: Reply<T>, ok: impl FnOnce(&mut String, T)) {
    match x {
        Reply::Ok(v) => out.text(CHAN, |b| ok(b, v)),
        Reply::Nack { code, text } => {
            out.text(CHAN, |b| {
                write!(b, "nack {r} {code} {text}").expect("String write");
            });
        }
        Reply::Silent => {}
    }
}

fn fill_line(b: &mut String, t: &Trade, px: &str) {
    let liq = match t.liquidity {
        Liquidity::Maker => 'm',
        Liquidity::Taker => 't',
    };
    write!(
        b,
        "{} {} {} {} {} {} {px} {} {liq}",
        t.voi,
        label(&t.label),
        t.exec,
        t.instrument,
        side(t.side),
        t.qty,
        t.fee
    )
    .expect("String write");
}

fn open_line(b: &mut String, r: u64, o: &Resting) {
    let px = match o.kind {
        OrderKind::Limit(p) => p,
        OrderKind::Market | OrderKind::Stop { .. } | OrderKind::Trail { .. } => Px::default(),
    };
    write!(
        b,
        "sopen {r} {} {} {} {} {} {px} {}",
        o.voi,
        label(&o.label),
        o.instrument,
        side(o.side),
        o.qty,
        o.filled
    )
    .expect("String write");
}

fn opt(w: &str) -> Option<Fixed<9>> {
    (w != "-").then(|| Fixed::parse(w).expect("number"))
}

impl Sim for LineSim {
    fn link_up(&mut self, _: &mut Exchange) {
        self.subs.clear();
    }

    fn request(&mut self, _: &mut Exchange, _: Time, _: &Request) -> Answer {
        Answer::Lost { sent: false }
    }

    fn frame(&mut self, ex: &mut Exchange, _: Time, _: Chan, frame: Frame<'_>, out: &mut Frames) {
        let Frame::Text(line) = frame else { return };
        let words: Vec<&str> = line.split_whitespace().collect();
        match words[..] {
            ["login"] => out.text(CHAN, |b| b.push_str("welcome")),
            ["ping"] => out.text(CHAN, |b| b.push_str("pong")),
            ["sub", inst, kind] => {
                let id = instrument(inst);
                self.subs.insert((id, kind.chars().next().expect("kind")));
                if kind == "k" {
                    let (seq, ls) = ex.book_snapshot(id);
                    out.text(CHAN, |b| {
                        write!(b, "book {inst} 0 {seq} s").expect("String write");
                        levels(b, &ls);
                    });
                }
            }
            ["unsub", inst, kind] => {
                self.subs
                    .remove(&(instrument(inst), kind.chars().next().expect("kind")));
            }
            ["new", req, lbl, inst, sd, qty_s, px, tif, _] => {
                let order_kind = if px == "mkt" {
                    OrderKind::Market
                } else {
                    OrderKind::Limit(Fixed::parse(px).expect("px"))
                };
                let tif = match tif {
                    "ioc" => Tif::Ioc,
                    "fok" => Tif::Fok,
                    _ => Tif::Gtc,
                };
                let qty = Fixed::parse(qty_s).expect("qty");
                let x = ex.place(lbl, instrument(inst), parse_side(sd), order_kind, tif, qty);
                reply(out, req.parse().expect("req"), x, |b, voi| {
                    write!(b, "ack {req} {voi}").expect("String write");
                });
            }
            ["amend", req, lbl, px, qty_s] => {
                let x = ex.amend(&Target::Label(lbl.to_owned()), opt(px), opt(qty_s));
                reply(out, req.parse().expect("req"), x, |b, o| {
                    let px = match o.kind {
                        OrderKind::Limit(p) => p,
                        OrderKind::Market | OrderKind::Stop { .. } | OrderKind::Trail { .. } => {
                            Px::default()
                        }
                    };
                    write!(b, "amended {req} {} {px} {}", o.voi, o.qty).expect("String write");
                });
            }
            ["cancel", req, lbl] => {
                let x = ex.cancel(&Target::Label(lbl.to_owned()));
                reply(out, req.parse().expect("req"), x, |b, voi| {
                    write!(b, "canceled {req} {voi}").expect("String write");
                });
            }
            ["cancelall", req, inst] => {
                let x = ex.cancel_all((inst != "-").then(|| instrument(inst)));
                reply(out, req.parse().expect("req"), x, |b, n| {
                    write!(b, "canceledall {req} {n}").expect("String write");
                });
            }
            ["account", req] => {
                for p in ex.positions() {
                    out.text(CHAN, |b| {
                        write!(b, "apos {req} {} {} {}", p.instrument, p.qty, p.avg_px)
                            .expect("String write");
                    });
                }
                for f in ex.funds() {
                    out.text(CHAN, |b| {
                        write!(b, "afunds {req} {} {} {}", f.asset, f.cash, f.unsettled)
                            .expect("String write");
                    });
                }
                out.text(CHAN, |b| {
                    write!(b, "accounted {req}").expect("String write");
                });
            }
            ["sync", req] => {
                let req: u64 = req.parse().expect("req");
                for o in ex.open() {
                    out.text(CHAN, |b| open_line(b, req, o));
                }
                for t in ex.fills() {
                    out.text(CHAN, |b| {
                        write!(b, "sfill {req} ").expect("String write");
                        fill_line(b, t, &t.px.to_string());
                    });
                }
                out.text(CHAN, |b| write!(b, "synced {req}").expect("String write"));
            }
            _ => panic!("line sim: unexpected frame {line:?}"),
        }
    }

    fn note(&mut self, _: &Exchange, _: Time, n: &Note, out: &mut Frames) {
        match n {
            Note::Fill(t) => out.text(CHAN, |b| {
                b.push_str("fill ");
                fill_line(b, t, &t.px.to_string());
            }),
            Note::Closed {
                voi,
                label: l,
                expired,
            } => out.text(CHAN, |b| {
                let k = if *expired { 'e' } else { 'c' };
                write!(b, "closed {voi} {} {k}", label(l)).expect("String write");
            }),
            Note::Book {
                instrument,
                prev,
                seq,
                levels: ls,
            } => {
                if self.subs.contains(&(*instrument, 'k')) {
                    out.text(CHAN, |b| {
                        write!(b, "book {instrument} {prev} {seq} d").expect("String write");
                        levels(b, ls);
                    });
                }
            }
            Note::Trade {
                instrument,
                id,
                px,
                qty,
                aggressor,
            } => {
                if self.subs.contains(&(*instrument, 't')) {
                    out.text(CHAN, |b| {
                        write!(b, "trade {instrument} {id} {px} {qty} {}", side(*aggressor))
                            .expect("String write");
                    });
                }
            }
            Note::Quote {
                instrument,
                bid,
                ask,
            } => {
                if self.subs.contains(&(*instrument, 'q')) {
                    let s = |x: Option<(Px, Px)>| {
                        x.map_or("- -".to_owned(), |(p, q)| format!("{p} {q}"))
                    };
                    out.text(CHAN, |b| {
                        write!(b, "quote {instrument} {} {}", s(*bid), s(*ask))
                            .expect("String write");
                    });
                }
            }
        }
    }

    fn bad(&mut self, ex: &Exchange, b: Bad, out: &mut Frames) {
        match b {
            Bad::Unparseable => out.text(CHAN, |s| s.push_str("@@@")),
            Bad::Precision => {
                let o = ex.open().next().expect("an open order");
                let t = Trade {
                    voi: o.voi,
                    label: o.label.clone(),
                    exec: venue::ExecId::new("xbad").expect("id"),
                    instrument: o.instrument,
                    side: o.side,
                    px: Px::default(),
                    qty: o.qty,
                    fee: Fixed::default(),
                    liquidity: Liquidity::Maker,
                };
                out.text(CHAN, |s| {
                    s.push_str("fill ");
                    fill_line(s, &t, "100.0000000001");
                });
            }
        }
    }
}
