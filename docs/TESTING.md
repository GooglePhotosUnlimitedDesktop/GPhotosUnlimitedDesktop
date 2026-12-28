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
| Languages | `crates/desktop-ui/tests/locale.rs` | Every sentence exists in both languages |

## Benchmarks

`cargo bench -p storage` and `cargo bench -p media-engine`.

## With a real account

Optional, manual and at your own risk. Use a dedicated account with a few files
you can lose. Never run experimental features on an important library. Record
what was confirmed in [PROVENANCE](PROVENANCE.md).
