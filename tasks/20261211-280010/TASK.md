# Stops in the mock exchange and in reconcile

- STATUS: OPEN
- PRIORITY: 40

Left from task 20261206-280004, for the first adapter that sets `Kinds.stop`
or `Kinds.trail`.

`mock::Exchange` does not hold stops, so the suite has no scenario for an
adapter with the caps: a stop accepted, amended, fired and filled.

`Orders::reconcile` does not emit `Triggered`. A stop that fired while the
link was down shows as `Amended` to its limit price. A fired stop that runs
as a market order, and a trail whose quantity changed at the venue, show
nothing.
