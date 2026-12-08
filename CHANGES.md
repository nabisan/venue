## Unreleased

## Release v0.2.0

- `Instrument` carries `value: Value` (`Linear(k)` or `Inverse(k)`) and
  `margin: Margin` (`Premium` or `Variation`) in place of `multiplier` and
  `inverse`. `Value::value(qty, px)` gives an additive value in the settle
  asset, so P&L is a difference of two values, rounded half to even once.
- `Event::Account(AccountEvent)`: `Funding`, `Settlement` (every open
  Variation position in one asset priced), `Delivery` (price in the
  instrument's own unit) and `Transfer`, each with a venue id so a
  re-read is idempotent.

## Release v0.1.0

- Initial release: common model (ids, `Order`, `Command`, `Event`),
  `Adapter` contract with `Out` and `Frames`, `InputRef` journal record with
  `BinIo` and `replay`, `orders::Orders` order-state table with reconcile and
  adoption, `session::Session`, `book::Sequencer`, `budget::Budget` with a
  cancel reserve, and `shell::run` over persistent_connection. Feature
  `suite`: `mock::Exchange` and the conformance scenarios.
