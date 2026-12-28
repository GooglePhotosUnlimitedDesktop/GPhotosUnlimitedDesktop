# Provenance

Where knowledge about the unofficial protocol came from, and how sure it is.

| Subject | Source | Confidence |
| --- | --- | --- |
| Hosts, paths and message layouts (`photos-protocol/src/endpoints.rs`, `messages.rs`) | gotohp, gpmc (MIT) | Observed upstream. Listing the library and thumbnails worked on a live account (2026-12-28); the rest was not checked |
| Field masks (`photos-protocol/src/library.rs`) | gpmc (MIT) | The same. The masks include constants captured upstream, such as field 22.2 and a token in 20.2; their meaning is unknown |
| Device identity sent with uploads | gotohp, gpmc (MIT) | The same |
| Sign-in form fields and signatures | gotohp, gpmc (MIT) | The server read the form and refused only a made-up token (2026-12-28). A sign-in with a live account worked the same day |
| Sign-in refusals: `Error=` line with status 400 or 403 | Observed by this project | Confirmed for `MissingDroidguard` (400) and `BadAuthentication` (403) |
| Accounting record: charge present, absent or no record | **Inference** from field layout | Unconfirmed. "No charge in a present record" is read as free, "no record" as unknown |
| Album privacy flag (2.14.1) | gpmc and inference | Any value other than the known one is treated as shared |
| Server deduplicates by SHA-1 | gotohp, gpmc, public reports | Consistent across sources |

The look follows public Material 3 values: colors from Material Web's baseline
tokens (v0_192), measures from m3.material.io and Compose Material 3. Success
and warning have no Material role and are this project's own, as is the pure
black variant, which darkens the baseline surfaces. The components come from
`gpui-kit-material`; the navigation, the lists on cards and the dialog surface
are built here. The navigation shrinks to icons below 1200 pixels, where the
large window class starts.

Rules followed:

- No endpoint, field or behavior is invented. What is not known is reported as
  unknown or not offered.
- Unknown data is an error or an "unknown" state, never a default value.
- Written independently: transfer engine, recovery state machine, markers,
  clean copies, scheduler, doctor and the interface.
