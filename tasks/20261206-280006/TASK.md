# Tick steps in Instrument

- STATUS: OPEN
- PRIORITY: 40

Deribit options tick by price band (tick_size_steps). venue_deribit keeps
the steps beside Instrument and hands Gate a copy with the tick at the
order price. Model steps in Instrument so every adapter and the engine see
the same rule.
