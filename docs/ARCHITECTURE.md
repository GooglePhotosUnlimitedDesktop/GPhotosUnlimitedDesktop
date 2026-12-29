# Architecture

GPhotosUnlimitedDesktop is a Cargo workspace. Dependencies point downwards only; the
window is one possible front end and the core never depends on it.

```text
desktop-ui        window, tray, localization            (binary GPhotosUnlimitedDesktop)
    |
application       use cases: Hub, queue, sync, recovery, backup, doctor
    |        \            \               \
photos-client  transfer-engine  storage   media-engine
    |               |             |            |
photos-protocol     +------- domain -----------+
```

| Crate | Responsibility | I/O |
| --- | --- | --- |
| `domain` | Accounts, media, settings, recovery state machine and safety gate | none |
| `photos-protocol` | Encoding and strict decoding of the unofficial protocol | none |
| `photos-client` | `PhotosApi` trait and its HTTP implementation | network |
| `storage` | SQLite, migrations, credential vault | disk, credential store |
| `media-engine` | Hashes, formats, metadata, markers, clean copies, scanning | disk |
| `transfer-engine` | Concurrency, bandwidth, temporary space, pause and cancel | timers |
| `application` | Everything the user can do | through the crates above |
| `desktop-ui` | GPUI Kit window; shows state, asks for confirmation | window system |

## Replaceable seams

- `PhotosApi` and `Connector`: the rest of the program knows nothing about
  HTTP or field numbers. The tests replace them with a simulated server.
- `SecretVault`: the operating system's store, or memory in tests.
- `Paths` and `Tuning`: folders and waiting times.

## Flow

`Hub` is the single entry point. Commands write to SQLite and return. The
queue loop starts what is ready, each transfer runs as its own Tokio task, and
the front end listens to `Hub::subscribe` and reads the state again. A future
command line can use the same `Hub`.

GPUI runs on the main thread; Tokio runs the network and disk work on its own
threads. Pages never block on either.

## Persistence

One SQLite database in WAL mode with numbered migrations in
`crates/storage/src/schema`. Reports over a whole library read through a second
connection, so that no page waits for them. Every account-owned row carries its account, and
queries require it. The database is checked when opened; a damaged one is
refused instead of being used.
