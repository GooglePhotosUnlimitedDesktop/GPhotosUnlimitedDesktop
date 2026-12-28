# Provenance

Where knowledge about the unofficial protocol came from, and how sure it is.

| Subject | Source | Confidence |
| --- | --- | --- |
| Hosts, paths and message layouts (`photos-protocol/src/endpoints.rs`, `messages.rs`) | gotohp, gpmc (MIT) | Observed upstream, not checked against a live account by this project |
| Field masks (`photos-protocol/src/library.rs`) | gpmc (MIT) | The same. The masks include constants captured upstream, such as field 22.2 and a token in 20.2; their meaning is unknown |
| Device identity sent with uploads | gotohp, gpmc (MIT) | The same |
| Sign-in form fields and signatures | gotohp, gpmc (MIT) | The same |
| Accounting record: charge present, absent or no record | **Inference** from field layout | Unconfirmed. "No charge in a present record" is read as free, "no record" as unknown |
| Album privacy flag (2.14.1) | gpmc and inference | Any value other than the known one is treated as shared |
| Server deduplicates by SHA-1 | gotohp, gpmc, public reports | Consistent across sources |

Rules followed:

- No endpoint, field or behavior is invented. What is not known is reported as
  unknown or not offered.
- Unknown data is an error or an "unknown" state, never a default value.
- Written independently: transfer engine, recovery state machine, markers,
  clean copies, scheduler, doctor and the interface.
