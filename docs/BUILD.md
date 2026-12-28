# Build

Requirements on Windows 10 or 11 x64: Rust stable (1.95 or later), Visual
Studio Build Tools with C++, CMake, Git. `scripts\setup.ps1` checks them.

| Task | Script | Command |
| --- | --- | --- |
| Development build | `scripts\dev.ps1` | `cargo run -p desktop-ui` |
| Simulated accounts, no network | `scripts\dev.ps1 -Demo` | `cargo run -p desktop-ui --example demo` |
| All checks | `scripts\test.ps1` | see [TESTING](TESTING.md) |
| Release build | `scripts\build-release.ps1` | `cargo build --release` |
| Portable ZIP | `scripts\package-portable.ps1` | |
| Installer (Inno Setup 6) | `scripts\package-installer.ps1` | |

Packages go to `dist` with their SHA-256. The packages are not signed, so
Windows may warn about an unknown publisher.

Data is kept in `%LOCALAPPDATA%\Photon Harbor`, or in `data` beside the
executable when a file named `portable` is there. Credentials are always in
Windows Credential Manager, also in the portable version.

## Other systems

The core crates are built and tested by CI on Linux and macOS. The window is
only built and tested on Windows; the others are not supported yet.
