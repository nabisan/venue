# Move the async stack to time_ns v0.3.0

- STATUS: OPEN
- PRIORITY: 50

timing_wheel, async_kernel and persistent_connection pin time_ns v0.2.0, so
InputRef writes Time as raw i64 through a private mirror enum. Once the stack
is on v0.3.0 with feature bin_prot, derive BinIo on InputRef directly and put
BinIo on events.
