use time_ns::{Span, Time};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Order,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    per_token: Span,
    capacity: i64,
    reserve: i64,
    credit: i64,
    at: Option<Time>,
}

impl Budget {
    pub fn new(capacity: u32, per_token: Span, reserve: u32) -> Budget {
        assert!(per_token > Span::ZERO && reserve < capacity);
        Budget {
            per_token,
            capacity: i64::from(capacity),
            reserve: i64::from(reserve),
            credit: i64::from(capacity) * per_token.ns(),
            at: None,
        }
    }

    pub fn unlimited() -> Budget {
        Budget::new(u32::MAX, Span::nanoseconds(1), 0)
    }

    fn refill(&mut self, now: Time) {
        let full = self.capacity.saturating_mul(self.per_token.ns());
        if let Some(at) = self.at {
            let dt = now.checked_since(at).map_or(0, |s| s.ns().max(0));
            self.credit = self.credit.saturating_add(dt).min(full);
        }
        self.at = Some(self.at.map_or(now, |a| a.max(now)));
    }

    pub fn tokens(&mut self, now: Time) -> i64 {
        self.refill(now);
        self.credit / self.per_token.ns()
    }

    pub fn take(&mut self, now: Time, class: Class) -> bool {
        let floor = match class {
            Class::Order => self.reserve,
            Class::Cancel => 0,
        };
        if self.tokens(now) > floor {
            self.credit -= self.per_token.ns();
            true
        } else {
            false
        }
    }
}
