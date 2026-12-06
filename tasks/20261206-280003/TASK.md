# bin_prot invalid-value read error

- STATUS: OPEN
- PRIORITY: 30

Text over 31 bytes is reported as ReadError::Depth because bin_prot has no
variant for a value outside the type's domain. Add one upstream and use it.
