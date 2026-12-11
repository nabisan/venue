use expect_test::expect;
use venue::{Basis, Caps, Kinds, OrderKind, Px, Side, Then, Tif};

use crate::common::{CAPS, Desk, amount, fraction, order, stop, trail, within};

pub(crate) fn submit_checks() {
    let mut d = Desk::new(CAPS);
    let mut n = 0;
    let mut next = |d: &mut Desk, kind: OrderKind| {
        n += 1;
        d.submit(order(n, Side::Sell, "10", kind));
    };
    next(&mut d, stop("95", within("0.5")));
    next(&mut d, stop("95", within("0")));
    next(&mut d, stop("95", Then::Market));
    next(
        &mut d,
        OrderKind::Stop {
            trigger: Px::lit("95"),
            on: Basis::Mark,
            then: Then::Market,
        },
    );
    next(&mut d, stop("95.3", within("0.5")));
    next(&mut d, stop("95", within("0.3")));
    next(&mut d, stop("95", within("-0.5")));
    next(&mut d, trail(fraction("0.05"), "0", within("0.5")));
    next(&mut d, trail(fraction("0.999999999"), "0", Then::Market));
    next(&mut d, trail(amount("5"), "1", Then::Market));
    next(&mut d, trail(fraction("0"), "0", within("0.5")));
    next(&mut d, trail(fraction("1"), "0", within("0.5")));
    next(&mut d, trail(fraction("-0.05"), "0", within("0.5")));
    next(&mut d, trail(amount("0"), "0", within("0.5")));
    next(&mut d, trail(amount("-5"), "0", within("0.5")));
    next(&mut d, trail(amount("5.3"), "0", within("0.5")));
    next(&mut d, trail(amount("5"), "-1", within("0.5")));
    next(&mut d, trail(amount("5"), "0.3", within("0.5")));
    next(&mut d, trail(amount("5"), "1", within("0.3")));
    let mut o = order(20, Side::Buy, "10", stop("105", within("0.5")));
    o.tif = Tif::Ioc;
    d.submit(o);
    o = order(21, Side::Sell, "10", stop("95", within("0.5")));
    o.post_only = true;
    d.submit(o);
    o = order(22, Side::Sell, "10", trail(amount("5"), "0", Then::Market));
    o.post_only = true;
    d.submit(o);
    d.submit(order(23, Side::Sell, "15", stop("95", within("0.5"))));
    d.submit(order(1, Side::Sell, "10", stop("95", within("0.5"))));
    expect!(
        r"
        > submit c1 sell 10 stop 95 then within 0.5
          sent
        > submit c2 sell 10 stop 95 then within 0
          sent
        > submit c3 sell 10 stop 95 then market
          sent
        > submit c4 sell 10 stop 95 on mark then market
          sent
        > submit c5 sell 10 stop 95.3 then within 0.5
          rejected c5 denied BadPx
        > submit c6 sell 10 stop 95 then within 0.3
          rejected c6 denied BadPx
        > submit c7 sell 10 stop 95 then within -0.5
          rejected c7 denied BadPx
        > submit c8 sell 10 trail 5 % step 0 then within 0.5
          sent
        > submit c9 sell 10 trail 99.9999999 % step 0 then market
          sent
        > submit c10 sell 10 trail 5 step 1 then market
          sent
        > submit c11 sell 10 trail 0 % step 0 then within 0.5
          rejected c11 denied BadPx
        > submit c12 sell 10 trail 100 % step 0 then within 0.5
          rejected c12 denied BadPx
        > submit c13 sell 10 trail -5 % step 0 then within 0.5
          rejected c13 denied BadPx
        > submit c14 sell 10 trail 0 step 0 then within 0.5
          rejected c14 denied BadPx
        > submit c15 sell 10 trail -5 step 0 then within 0.5
          rejected c15 denied BadPx
        > submit c16 sell 10 trail 5.3 step 0 then within 0.5
          rejected c16 denied BadPx
        > submit c17 sell 10 trail 5 step -1 then within 0.5
          rejected c17 denied BadPx
        > submit c18 sell 10 trail 5 step 0.3 then within 0.5
          rejected c18 denied BadPx
        > submit c19 sell 10 trail 5 step 1 then within 0.3
          rejected c19 denied BadPx
        > submit c20 buy 10 stop 105 then within 0.5 ioc
          sent
        > submit c21 sell 10 stop 95 then within 0.5 post-only
          rejected c21 denied BadPx
        > submit c22 sell 10 trail 5 step 0 then market post-only
          rejected c22 denied BadPx
        > submit c23 sell 15 stop 95 then within 0.5
          rejected c23 denied BadQty
        > submit c1 sell 10 stop 95 then within 0.5
          rejected c1 denied Duplicate
        "
    );
}

pub(crate) fn without_the_caps() {
    let only = |stop, trail| Caps {
        kinds: Kinds {
            stop,
            trail,
            ..CAPS.kinds
        },
        ..CAPS
    };
    for (name, caps) in [
        ("stop only", only(true, false)),
        ("trail only", only(false, true)),
        ("neither", only(false, false)),
    ] {
        println!("{name}");
        let mut d = Desk::new(caps);
        d.submit(order(1, Side::Sell, "10", stop("95", within("0.5"))));
        d.submit(order(
            2,
            Side::Sell,
            "10",
            trail(amount("5"), "0", Then::Market),
        ));
    }
    expect!(
        r"
        stop only
        > submit c1 sell 10 stop 95 then within 0.5
          sent
        > submit c2 sell 10 trail 5 step 0 then market
          rejected c2 denied Unsupported
        trail only
        > submit c1 sell 10 stop 95 then within 0.5
          rejected c1 denied Unsupported
        > submit c2 sell 10 trail 5 step 0 then market
          sent
        neither
        > submit c1 sell 10 stop 95 then within 0.5
          rejected c1 denied Unsupported
        > submit c2 sell 10 trail 5 step 0 then market
          rejected c2 denied Unsupported
        "
    );
}
