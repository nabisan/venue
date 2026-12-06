mod adapter;
mod conformance;
mod shell;
mod sim;

use conformance::conformance;
use shell::reconnect;

expect_test::main!(conformance, reconnect);
