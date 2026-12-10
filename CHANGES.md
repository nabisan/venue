## Release v0.3.1

- `shell::Conn::why()`, default `None`: why the peer ended the connection
  (a close code and reason, or the transport error). The shell puts it in
  `Link::Down` instead of "closed by peer" when the connection gives one.

## Release v0.3.0

- `Value::price(qty, amount)`, the inverse of `Value::value`: the price at
  which `qty` is worth `amount`.
- `Command::Snapshot` answered by one `Report::Snapshot { id, ts,
  positions, balances }`: every non-zero `Pos { instrument, qty, avg_px }`
  and every `Funds { asset, cash, unsettled }` of the account, read
  together. Only while ready; a link drop discards it. Ids increase for
  the life of the adapter. `Report::Position` and `Report::Balance` are
  removed.
- Suite: `Step::Funds`, account state in `mock::Exchange`, and the
  snapshot scenarios.
- Channels. `Adapter::channels()` names the sockets an adapter uses as
  `Chan(u8)`. `InputRef::Frame` and `InputRef::Link` carry the channel,
  `Frames` entries carry the channel they go out on, and `Adapter::frame`
  and `Adapter::link` take it.
- Requests. `Out::request(Request { id, method, target, body })` asks for one
  HTTP exchange; the answer comes back as `InputRef::Reply { id, reply }`
  with `Reply::Response { status, body }`, `Reply::Lost { sent }` or
  `Reply::Timeout`, through the new `Adapter::reply`. Ids are the adapter's.
- `Out::close(chan, why)` closes one channel; `Out::close_all(why)` closes
  every channel that is up. `Out.close` is a `Vec<Close>`. A fault in
  `Orders` closes all; `Session::new(chan, heartbeat)` closes its own.
- `Caps.sep: Sep` (`Dot` or `Dash`): the label is `<tag><sep><coid>`.
  `Tag::label` and `Tag::parse` take the separator.
- `shell::run(h, adapter, Links { connect, fetch, retry }, ..)`: one
  `persistent_connection` per channel from `connect(chan)`, a `Fetch` for
  requests (`NoFetch` answers `Lost { sent: false }`). A channel closed by
  the adapter, by a failed send or by its peer goes down alone and
  reconnects alone; frames from a connection already replaced are dropped.
- Suite: `Sim::frame` takes the channel, `Sim::request` answers requests,
  every channel goes up and down with the one mock session, and the journal
  check covers requests.
- The `InputRef` shape digest changes; older journals are refused.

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
