use fixed::Fixed;
use venue::{Amount, Px, Qty, Value};

fn v(rule: Value, q: &str, p: &str) -> Option<Amount> {
    rule.value(Qty::lit(q), Px::lit(p))
}

fn one() -> Amount {
    Fixed::lit("1")
}

#[test]
fn linear_is_qty_times_k_times_px() {
    assert_eq!(
        v(Value::Linear(one()), "0.5", "3000.25"),
        Some(Fixed::lit("1500.125"))
    );
    assert_eq!(
        v(Value::Linear(Fixed::lit("0.001")), "3", "100"),
        Some(Fixed::lit("0.3"))
    );
    assert_eq!(v(Value::Linear(one()), "-2", "10"), Some(Fixed::lit("-20")));
}

#[test]
fn inverse_pnl_is_qty_times_reciprocal_difference() {
    let rule = Value::Inverse(one());
    let at = |p| v(rule, "1000", p).expect("value");
    assert_eq!(at("50000"), Fixed::lit("-0.02"));
    assert_eq!(at("55000"), Fixed::lit("-0.018181818"));
    assert_eq!(
        at("55000").checked_sub(at("50000")),
        Some(Fixed::lit("0.001818182"))
    );
}

#[test]
fn inverse_short_gains_when_price_falls() {
    let rule = Value::Inverse(one());
    let at = |p| v(rule, "-1000", p).expect("value");
    assert_eq!(
        at("40000").checked_sub(at("50000")),
        Some(Fixed::lit("0.005"))
    );
}

#[test]
fn rounds_half_to_even_once() {
    let rule = Value::Inverse(one());
    assert_eq!(v(rule, "0.000000005", "10"), Some(Fixed::lit("0")));
    assert_eq!(
        v(rule, "0.000000015", "10"),
        Some(Fixed::lit("-0.000000002"))
    );
}

#[test]
fn zero_price_and_overflow_are_none() {
    assert_eq!(v(Value::Inverse(one()), "1000", "0"), None);
    assert_eq!(v(Value::Linear(one()), "9000000000", "2"), None);
}
