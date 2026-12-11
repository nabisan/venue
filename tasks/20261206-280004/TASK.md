# Stops and more order kinds

- STATUS: OPEN
- PRIORITY: 80

v0.1 has limit and market, gtc/ioc/fok, post-only and reduce-only. Add stop
and stop-limit (trigger price, trigger reference) with their Caps and suite
scenarios once venue_deribit needs them.

2026-12-11: chosen to do, with a trailing kind beside stop and stop-limit: the
trigger follows the price at a fixed distance, given as an amount or as a
fraction of the price. matcher task 20261210-420003 fills them on paper.
