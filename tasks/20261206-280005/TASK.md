# Per-order status query on timeout

- STATUS: OPEN
- PRIORITY: 40

An ack timeout makes the adapter resync everything, which denies commands
while syncing. Deribit get_order_state_by_label and IBKR open-order queries
can settle one order instead; add a single-order reconcile to Orders that
keeps the Lost/Canceled rules.
