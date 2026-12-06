## Unreleased

## Release v0.1.0

- Initial release: common model (ids, `Order`, `Command`, `Event`),
  `Adapter` contract with `Out` and `Frames`, `InputRef` journal record with
  `BinIo` and `replay`, `orders::Orders` order-state table with reconcile and
  adoption, `session::Session`, `book::Sequencer`, `budget::Budget` with a
  cancel reserve, and `shell::run` over persistent_connection. Feature
  `suite`: `mock::Exchange` and the conformance scenarios.
