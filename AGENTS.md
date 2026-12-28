# Guide for coding agents

Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and
[CONTRIBUTING.md](CONTRIBUTING.md) first; their rules apply to you.

- Rust only. No web view, JavaScript, Python or Java at run time.
- `domain` has no I/O. `desktop-ui` has no business rules.
- The interface uses GPUI Kit and theme tokens, never fixed colors.
- User text: `crates/desktop-ui/locales/app.yml`, English and Brazilian
  Portuguese. `tests/locale.rs` fails when a key is missing.
- Never run destructive operations against a real account. Use
  `cargo run -p desktop-ui --example demo` to look at the window.

Before finishing:

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
