use venue::Instrument;
use venue::suite::{Fixture, Settings, run_all};

use crate::adapter::{CAPS, Line};
use crate::sim::LineSim;

pub(crate) struct LineFixture;

impl Fixture for LineFixture {
    type A = Line;
    type S = LineSim;

    fn adapter(&self, s: &Settings, instruments: &[Instrument]) -> Line {
        Line::new(s, instruments)
    }

    fn sim(&self, _: &Settings) -> LineSim {
        LineSim::default()
    }
}

pub(crate) fn conformance() {
    run_all(&LineFixture, CAPS);
}
