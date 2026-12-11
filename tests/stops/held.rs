use expect_test::expect;
use fixed::Fixed;
use venue::orders::Fact;
use venue::{ClientOrderId, ExecId, Fill, Liquidity, Open, Px, Qty, Side, Symbol, Then, Ts};

use crate::common::{CAPS, Desk, T0, amount, fraction, order, perp, stop, trail, voi, within};

pub(crate) fn amends() {
    let mut d = Desk::new(CAPS);
    d.submit(order(1, Side::Sell, "20", stop("95", within("0.5"))));
    d.ack(1);
    d.amend(1, Some("94"), None);
    d.amended(1, "94", "20");
    d.show(1);
    d.amend(1, Some("94"), None);
    d.amend(1, Some("94.3"), None);
    d.amend(1, None, Some("30"));
    d.amended(1, "94", "30");
    d.show(1);
    d.submit(order(
        2,
        Side::Sell,
        "20",
        trail(fraction("0.05"), "0", within("0.5")),
    ));
    d.ack(2);
    d.amend(2, Some("94"), None);
    d.amend(2, Some("94"), Some("30"));
    d.amend(2, None, Some("20"));
    d.amend(2, None, Some("30"));
    d.amended(2, "97", "30");
    d.show(2);
    d.cancel(1);
    d.venue(
        "canceled c1",
        Fact::Canceled {
            coid: Some(ClientOrderId(1)),
            voi: None,
            venue_ts: None,
        },
    );
    d.show(1);
    expect!(
        r"
        > submit c1 sell 20 stop 95 then within 0.5
          sent
        < ack c1
          accepted c1
        > amend c1 px 94
          sent
        < amended c1 px 94 qty 20
          amended c1 px 94 qty 20
          c1: Working, 0 of 20, stop 94 then within 0.5
        > amend c1 px 94
          amend-rejected c1 denied NoChange
        > amend c1 px 94.3
          amend-rejected c1 denied BadPx
        > amend c1 qty 30
          sent
        < amended c1 px 94 qty 30
          amended c1 px 94 qty 30
          c1: Working, 0 of 30, stop 94 then within 0.5
        > submit c2 sell 20 trail 5 % step 0 then within 0.5
          sent
        < ack c2
          accepted c2
        > amend c2 px 94
          amend-rejected c2 denied Unsupported
        > amend c2 px 94 qty 30
          amend-rejected c2 denied Unsupported
        > amend c2 qty 20
          amend-rejected c2 denied NoChange
        > amend c2 qty 30
          sent
        < amended c2 px 97 qty 30
          amended c2 px 97 qty 30
          c2: Working, 0 of 30, trail 5 % step 0 then within 0.5
        > cancel c1
          sent
        < canceled c1
          canceled c1
          c1: Done, 0 of 30, stop 94 then within 0.5
        "
    );
}

fn fill(coid: u64, exec: &str, px: &str, qty: &str) -> Fact {
    Fact::Fill {
        coid: Some(ClientOrderId(coid)),
        fill: Fill {
            instrument: perp(),
            side: Side::Sell,
            voi: Some(voi(coid)),
            exec: ExecId::new(exec).expect("exec"),
            px: Px::lit(px),
            qty: Qty::lit(qty),
            fee: Fixed::default(),
            fee_asset: Symbol::new("BTC").expect("symbol"),
            liquidity: Liquidity::Taker,
            ts: Ts::local(T0),
        },
    }
}

pub(crate) fn fires() {
    let mut d = Desk::new(CAPS);
    println!("a sell stop, then a limit");
    d.submit(order(1, Side::Sell, "20", stop("95", within("0.5"))));
    d.ack(1);
    d.triggered(1, "95");
    d.show(1);
    d.triggered(1, "95");
    d.amend(1, Some("94"), None);
    d.amended(1, "94", "20");
    d.venue("fill c1 10 @ 94", fill(1, "x1", "94", "10"));
    d.show(1);
    println!("a buy stop, then a limit");
    d.submit(order(2, Side::Buy, "10", stop("105", within("0.5"))));
    d.ack(2);
    d.triggered(2, "105");
    d.show(2);
    println!("a stop, then market");
    d.submit(order(3, Side::Sell, "10", stop("95", Then::Market)));
    d.ack(3);
    d.triggered(3, "95");
    d.show(3);
    d.amend(3, Some("94"), None);
    println!("a trail: the venue names the trigger it fired at");
    d.submit(order(
        4,
        Side::Sell,
        "10",
        trail(amount("5"), "1", within("0.5")),
    ));
    d.ack(4);
    d.triggered(4, "99");
    d.show(4);
    d.venue("fill c4 10 @ 98.5", fill(4, "x2", "98.5", "10"));
    d.show(4);
    expect!(
        r"
        a sell stop, then a limit
        > submit c1 sell 20 stop 95 then within 0.5
          sent
        < ack c1
          accepted c1
        < triggered c1 at 95
          triggered c1 at 95
          c1: Working, 0 of 20, limit 94.5
        < triggered c1 at 95
        > amend c1 px 94
          sent
        < amended c1 px 94 qty 20
          amended c1 px 94 qty 20
        < fill c1 10 @ 94
          filled c1 10 @ 94 leaves 10
          c1: Working, 10 of 20, limit 94
        a buy stop, then a limit
        > submit c2 buy 10 stop 105 then within 0.5
          sent
        < ack c2
          accepted c2
        < triggered c2 at 105
          triggered c2 at 105
          c2: Working, 0 of 10, limit 105.5
        a stop, then market
        > submit c3 sell 10 stop 95 then market
          sent
        < ack c3
          accepted c3
        < triggered c3 at 95
          triggered c3 at 95
          c3: Working, 0 of 10, market
        > amend c3 px 94
          amend-rejected c3 denied BadPx
        a trail: the venue names the trigger it fired at
        > submit c4 sell 10 trail 5 step 1 then within 0.5
          sent
        < ack c4
          accepted c4
        < triggered c4 at 99
          triggered c4 at 99
          c4: Working, 0 of 10, limit 98.5
        < fill c4 10 @ 98.5
          filled c4 10 @ 98.5 leaves 0
          c4: Done, 10 of 10, limit 98.5
        "
    );
}

pub(crate) fn strays() {
    let mut d = Desk::new(CAPS);
    println!("fired before the ack");
    d.submit(order(1, Side::Sell, "10", stop("95", within("0"))));
    d.triggered(1, "95");
    d.show(1);
    println!("fired twice, not a stop, not ours, finished");
    d.triggered(1, "95");
    let limit = venue::OrderKind::Limit(Px::lit("100"));
    d.submit(order(2, Side::Sell, "10", limit));
    d.ack(2);
    d.triggered(2, "95");
    d.triggered(9, "95");
    d.submit(order(3, Side::Sell, "10", stop("95", within("0"))));
    d.ack(3);
    d.venue(
        "canceled c3",
        Fact::Canceled {
            coid: Some(ClientOrderId(3)),
            voi: None,
            venue_ts: None,
        },
    );
    d.triggered(3, "95");
    let s = d.orders.stats();
    println!("  stray {} ignored {}", s.stray, s.ignored);
    expect!(
        r"
        fired before the ack
        > submit c1 sell 10 stop 95 then within 0
          sent
        < triggered c1 at 95
          accepted c1
          triggered c1 at 95
          c1: Working, 0 of 10, limit 95
        fired twice, not a stop, not ours, finished
        < triggered c1 at 95
        > submit c2 sell 10 limit 100
          sent
        < ack c2
          accepted c2
        < triggered c2 at 95
        < triggered c9 at 95
        > submit c3 sell 10 stop 95 then within 0
          sent
        < ack c3
          accepted c3
        < canceled c3
          canceled c3
        < triggered c3 at 95
          stray 1 ignored 3
        "
    );
}

pub(crate) fn reconciled() {
    let mut d = Desk::new(CAPS);
    d.submit(order(1, Side::Sell, "20", stop("95", within("0.5"))));
    d.ack(1);
    d.submit(order(2, Side::Sell, "20", stop("90", within("0.5"))));
    d.ack(2);
    let open = [
        Open {
            coid: Some(ClientOrderId(1)),
            voi: voi(1),
            instrument: perp(),
            side: Side::Sell,
            kind: stop("96", within("0.5")),
            qty: Qty::lit("30"),
            filled: Qty::default(),
        },
        Open {
            coid: Some(ClientOrderId(2)),
            voi: voi(2),
            instrument: perp(),
            side: Side::Sell,
            kind: venue::OrderKind::Limit(Px::lit("89.5")),
            qty: Qty::lit("20"),
            filled: Qty::default(),
        },
    ];
    d.reconcile("c1 stop 96 qty 30, c2 limit 89.5", &open);
    d.show(1);
    d.show(2);
    expect!(
        r"
        > submit c1 sell 20 stop 95 then within 0.5
          sent
        < ack c1
          accepted c1
        > submit c2 sell 20 stop 90 then within 0.5
          sent
        < ack c2
          accepted c2
        < open at the venue: c1 stop 96 qty 30, c2 limit 89.5
          amended c1 px 96 qty 30
          amended c2 px 89.5 qty 20
          c1: Working, 0 of 30, stop 96 then within 0.5
          c2: Working, 0 of 20, limit 89.5
        "
    );
}
