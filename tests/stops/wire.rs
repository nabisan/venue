use std::fmt::Write as _;

use expect_test::expect;
use venue::{ClientOrderId, Command, OrderKind, Px, Qty, Side, Then};

use crate::common::{amount, fraction, order, stop, text, trail, within};

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::new(), |mut s, x| {
        write!(s, "{x:02x}").expect("String write");
        s
    })
}

pub(crate) fn wire() {
    let kinds = [
        OrderKind::Limit(Px::lit("100")),
        OrderKind::Market,
        stop("95", within("0.5")),
        stop("95", Then::Market),
        trail(fraction("0.05"), "0", within("0.5")),
        trail(amount("5"), "1", Then::Market),
    ];
    for k in kinds {
        let o = order(7, Side::Sell, "10", k);
        let cmd = Command::Submit(o);
        let b = bin_prot::to_vec(&cmd);
        assert_eq!(bin_prot::from_slice::<Command>(&b), Ok(cmd));
        println!("submit {}\n  {}", text(&o), hex(&b));
    }
    let rest = [
        (
            "amend c7 px 94 qty 20",
            Command::Amend {
                coid: ClientOrderId(7),
                px: Some(Px::lit("94")),
                qty: Some(Qty::lit("20")),
            },
        ),
        (
            "cancel c7",
            Command::Cancel {
                coid: ClientOrderId(7),
            },
        ),
    ];
    for (name, cmd) in rest {
        let b = bin_prot::to_vec(&cmd);
        assert_eq!(bin_prot::from_slice::<Command>(&b), Ok(cmd));
        println!("{name}\n  {}", hex(&b));
    }
    println!("shape of Command: {}", bin_prot::digest::<Command>());
    expect!(
        r"
        submit sell 10 limit 100
          000701084254432d5045525001fc00e40b540200000000fc00e8764817000000000000
        submit sell 10 market
          000701084254432d5045525001fc00e40b540200000001000000
        submit sell 10 stop 95 then within 0.5
          000701084254432d5045525001fc00e40b540200000002fc00f6701e160000000001fd0065cd1d000000
        submit sell 10 stop 95 then market
          000701084254432d5045525001fc00e40b540200000002fc00f6701e160000000000000000
        submit sell 10 trail 5 % step 0 then within 0.5
          000701084254432d5045525001fc00e40b54020000000301fd80f0fa02000001fd0065cd1d000000
        submit sell 10 trail 5 step 1 then market
          000701084254432d5045525001fc00e40b54020000000300fc00f2052a01000000fd00ca9a3b0000000000
        amend c7 px 94 qty 20
          010701fc002cd6e21500000001fc00c817a804000000
        cancel c7
          0207
        shape of Command: 89ab26f12b7f941c28326618d2e5d7de
        "
    );
}
