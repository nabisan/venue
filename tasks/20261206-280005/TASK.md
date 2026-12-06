# Per-order status query on timeout

- STATUS: OPEN
- PRIORITY: 40

An ack timeout makes the adapter resync everything, which denies commands
while syncing. Deribit get_order_state_by_label and IBKR open-order queries
can settle one order instead; add a single-order reconcile to Orders that
keeps the Lost/Canceled rules.

Deribit probe P4 (venue_deribit fixtures/probe/P4.txt): get_order_state on
an order cancelled 33 min earlier returns 10004 order_not_found, while
filled orders stay queryable. Not-found must not settle an order as
Canceled; it keeps the Lost rule.
