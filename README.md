<p align="center"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="crates/desktop-ui/assets/logo-light.svg">
  <img src="crates/desktop-ui/assets/logo-dark.svg" width="96" alt="">
</picture></p>

# GPhotosUnlimitedDesktop

A native desktop program, written in Rust, to manage one or many Google Photos
libraries: back up folders, download, organize, compare accounts and
understand what uses storage.

> **Unofficial.** GPhotosUnlimitedDesktop is not made, endorsed or supported by
> Google. It uses an undocumented protocol that can change or stop working, and
> using it may be against Google's terms. It is tested against a simulated
> server, and **only partly confirmed on live accounts**: see
> [what was](docs/LIMITATIONS.md). Start with files you can lose.

## What it does

- **Accounts**: as many as you want, isolated from each other, with credentials
  in the operating system's store.
- **Library**: search, filters, albums, favorites, archive, trash and restore.
- **Upload and backup**: drag and drop, folders, watching, schedules, filters.
  Local files are never deleted unless you ask, and then only with proof that
  the server has them.
- **Download**: selections, albums, filters or everything, in seven folder
  layouts, with resume and integrity checks.
- **Transfer center**: pages, search, priorities, pause, history, live speed, sounds; automatic, custom
  or unlimited parallelism.
- **Storage audit and Backup Doctor**: what uses storage, what failed, why, and
  what can be done.
- **Replicate**: copy what another account is missing.
- **Duplicates, metadata and clean copies**: local tools that never change your
  originals.
- **Quota recovery (experimental)**: replaces items that use
  storage with verified copies that the server reports as free.
  [How it protects your files](docs/QUOTA_RECOVERY.md).

What works, what is experimental and what is missing is listed in
[Status and limitations](docs/LIMITATIONS.md).

## Install

Get the package for your system from
[Releases](https://github.com/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop/releases).
The packages are free and **not signed**, since certificates are paid, so the
system warns about them. Each one has a `.sha256` file to check it with.

- **Windows 10 or 11 x64**: run the `setup.exe`, or unpack the portable ZIP. If
  SmartScreen appears, choose *More info > Run anyway*.
- **macOS**: `arm64` is for Apple silicon and `x86_64` for Intel. Unpack, move the
  application to *Applications* and open it. macOS blocks it the first time:
  allow it in *System Settings > Privacy & Security > Open Anyway*.
- **Linux x64**: unpack and run `./install.sh`. It needs a Vulkan driver, and a
  keyring such as GNOME Keyring or KWallet.

## Try it without an account

```powershell
cargo run -p desktop-ui --example demo
```

This opens the real window with simulated accounts and no network.

## Build

On Windows 10 or 11 x64: Rust stable, Visual Studio Build Tools (C++) and CMake.

```powershell
.\scripts\setup.ps1
.\scripts\build-release.ps1
```

See [Build](docs/BUILD.md) for Linux, macOS, the portable package and the
installer.

## Documentation

| For users | For developers |
| --- | --- |
| [Status and limitations](docs/LIMITATIONS.md) | [Architecture](docs/ARCHITECTURE.md) |
| [Signing in](docs/AUTHENTICATION.md) | [Protocol](docs/PROTOCOL.md) |
| [Multiple accounts](docs/MULTI_ACCOUNT.md) | [Transfer engine](docs/TRANSFER_ENGINE.md) |
| [Quota recovery](docs/QUOTA_RECOVERY.md) | [Testing](docs/TESTING.md) |
| [Temporary storage](docs/CACHE_MANAGEMENT.md) | [Threat model](docs/THREAT_MODEL.md) |
| [Roadmap](docs/ROADMAP.md) | [References](docs/REFERENCES.md), [provenance](docs/PROVENANCE.md), [licenses](docs/LICENSE_COMPLIANCE.md) |

## Privacy

No telemetry and no servers of our own. The program talks to Google, and to
GitHub to look for new versions, at the start and once a day. That can be turned
off in the settings.

## License

[Apache-2.0](LICENSE). See [third-party notices](THIRD_PARTY_NOTICES.md).
Google Photos and its logo are trademarks of Google LLC. This project is not
affiliated with Google; see [licenses](docs/LICENSE_COMPLIANCE.md).
