mod adapter;
mod channels;
mod conformance;
mod shell;
mod sim;

use channels::channels;
use conformance::conformance;
use shell::reconnect;

expect_test::main!(channels, conformance, reconnect);
