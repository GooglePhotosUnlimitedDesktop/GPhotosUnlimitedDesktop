# Testing

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`scripts\test.ps1` runs the three. No test uses the network or a real account.

| Level | Where | What |
| --- | --- | --- |
| Rules | `crates/domain` | Every recovery transition, every reason that blocks a trash request |
| Protocol | `crates/photos-protocol` | Encoding, strict decoding, damaged input |
| HTTP | `crates/photos-client` | Mock server: expired session, 429, 500, timeouts, cut and wrong answers |
| Files | `crates/media-engine` | Hashes, markers proven reversible, clean copies, names |
| Limits | `crates/transfer-engine` | Concurrency, bandwidth, space reservations, pause and cancel |
| Database | `crates/storage` | Migrations, account isolation, queue, recovery records |
| Use cases | `crates/application/tests` | Whole flows on a simulated server with injected faults and restarts |
| Window | `crates/desktop-ui/tests/window.rs` | Pages, confirmations and account switching, without a display |
| Flows | `crates/desktop-ui/tests/flows.rs` | What a user does on each page, with real clicks and keys |
| Audit | `crates/desktop-ui/tests/audit.rs` | Every control of every page answers a click, has a name and fits, from 600x560 to 1920x1000 in every language |
| Languages | `crates/desktop-ui/tests/locale.rs` | Every sentence exists in all ten languages, with the same values and the plural forms of each |

## Benchmarks

`cargo bench -p storage` and `cargo bench -p media-engine`.

Measured on 2026-12-28 on a laptop with an Intel Core i5-9300H and an SSD,
Windows 11, other programs open. The numbers move by half between runs, so
they show orders of magnitude, not a promise.

| What | Time |
| --- | --- |
| Library of 100,000 items: the 200 newest | about 1 ms |
| The same, 200 from the middle | about 15 ms (625 ms before the covering index) |
| The 200 largest items that use storage | about 110 ms |
| Count the results of a search | about 70 ms |
| Storage audit | about 410 ms |
| Store 1,000 synchronized items | 300 to 550 ms |
| SHA-1 and SHA-256 of a file, together | about 100 MiB/s |

The release program showed its window in 1.7 s and used 83 MB of memory
with no account and nothing to do.

## The window on other systems

CI opens the demo with a virtual display on Linux and on macOS runners
(`scripts/window-check.sh`), fails if it closes by itself and keeps a picture
of it as an artifact.

## With a real account

Optional, manual and at your own risk. Use a dedicated account with a few files
you can lose. Never run experimental features on an important library. Record
what was confirmed in [PROVENANCE](PROVENANCE.md).
