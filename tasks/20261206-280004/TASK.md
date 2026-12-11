# Stops and more order kinds

- STATUS: CLOSED
- PRIORITY: 80

v0.1 has limit and market, gtc/ioc/fok, post-only and reduce-only. Add stop
and stop-limit (trigger price, trigger reference) with their Caps and suite
scenarios once venue_deribit needs them.

2026-12-11: chosen to do, with a trailing kind beside stop and stop-limit: the
trigger follows the price at a fixed distance, given as an amount or as a
fraction of the price. matcher task 20261210-420003 fills them on paper.

2026-12-11: design on the page, group "stops and trails", waiting for
approval. It covers venue v0.4.0, matcher v0.2.0 (task 20261210-420003) and
venue_paper v0.3.0.

Found while designing: NSE has refused stop-loss market orders on index and
stock options since 2021-09-27 (circular NSE/FAOP/49677), so a stop on an
option becomes a limit order when it fires. No broker read trails by a
fraction of the price; Upstox, Dhan and Deribit trail by an amount and a step.
Deribit's stop and trailing types are not on its options.

Decided 2026-12-11: the paper venue takes both forms after a stop fires,
market and limit, on every instrument, with no flag on a listing. On a live
venue the broker's adapter refuses what its exchange refuses.

Also decided 2026-12-11: a stop that is already reached when it arrives is
rejected, not fired; the train to v0.4.0 covers the crates in the roundtrip
probe's build, and venue_dhan, venue_deribit, journal and recon move when
they next change.

Done in v0.4.0: `OrderKind::Stop` and `Trail` with `Then`, `Gap` and `Basis`,
`Kinds.stop` and `Kinds.trail`, `OrderEvent::Triggered`, the submit and amend
rules in `orders`, and the suite scenarios for an adapter without the caps.
tests/stops holds the transcripts. The bytes of a `Limit` or `Market` submit,
an amend and a cancel are those of v0.3.1 (printed from the v0.3.1 tag and
compared). What is left is task 20261211-280010.
