## Unreleased

## Release v0.2.0

- `Instrument` carries `value: Value` (`Linear(k)` or `Inverse(k)`) and
  `margin: Margin` (`Premium` or `Variation`) in place of `multiplier` and
  `inverse`. `Value::value(qty, px)` gives an additive value in the settle
  asset, so P&L is a difference of two values, rounded half to even once.
  `Value::price(qty, amount)` is its inverse: the price at which `qty` is
  worth `amount`.
- `Event::Account(AccountEvent)`: `Funding`, `Settlement` (every open
  Variation position in one asset priced), `Delivery` (price in the
  instrument's own unit) and `Transfer`, each with a venue id so a
  re-read is idempotent.
- `Command::Snapshot` answered by one `Report::Snapshot { id, ts,
  positions, balances }`: every non-zero `Pos { instrument, qty, avg_px }`
  and every `Funds { asset, cash, unsettled }` of the account, read
  together. Only while ready; a link drop discards it. Ids increase for
  the life of the adapter. `Report::Position` and `Report::Balance` are
  removed. The `InputRef` shape digest changes.
- Suite: `Step::Funds`, account state in `mock::Exchange`, and the
  snapshot scenarios.

## Release v0.1.0

- Initial release: common model (ids, `Order`, `Command`, `Event`),
  `Adapter` contract with `Out` and `Frames`, `InputRef` journal record with
  `BinIo` and `replay`, `orders::Orders` order-state table with reconcile and
  adoption, `session::Session`, `book::Sequencer`, `budget::Budget` with a
  cancel reserve, and `shell::run` over persistent_connection. Feature
  `suite`: `mock::Exchange` and the conformance scenarios.
