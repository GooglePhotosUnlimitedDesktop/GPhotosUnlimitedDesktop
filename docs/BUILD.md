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

The names of the packages are part of the update: installed copies look for
them, with the SHA-256 that GitHub states, in the latest published release. See
`crates/application/src/updates.rs`.

Data is kept in `%LOCALAPPDATA%\GPhotosUnlimitedDesktop`, or in `data` beside the
executable when a file named `portable` is there. Credentials are always in
Windows Credential Manager, also in the portable version.

## Linux

`scripts/linux-deps.sh` installs what Debian and Ubuntu need. The window needs
a Vulkan driver, and credentials need a Secret Service, such as GNOME Keyring
or KWallet.

`scripts/package-linux.sh` writes `dist/GPhotosUnlimitedDesktop-<version>-linux-<arch>.tar.gz`.
Inside it, `./install.sh` installs for the current user and
`./install.sh --remove` takes it away. Data is kept in
`~/.local/share/GPhotosUnlimitedDesktop`.

## macOS

Xcode's command line tools and CMake are needed. `scripts/package-macos.sh`
writes a ZIP with `GPhotosUnlimitedDesktop.app`. It is not signed by an Apple developer
nor notarized, so macOS blocks it until the user allows it in *System Settings
> Privacy & Security*. Data is kept in `~/Library/Application Support/GPhotosUnlimitedDesktop`.
