mod checks;
mod common;
mod held;
mod wire;

use checks::{submit_checks, without_the_caps};
use held::{amends, fires, reconciled, strays};
use wire::wire;

expect_test::main!(
    submit_checks,
    without_the_caps,
    amends,
    fires,
    strays,
    reconciled,
    wire
);
