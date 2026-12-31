**New in 1.1.0:**

- **Faster long queues.** One failed answer from Google no longer slows down all other items.
- **Transfers in pages**, with a search by name and the number of finished ones.
- **Sounds** when everything finished, for each item, or when something needs you. Choose among six.
- **Clear local cache**, and an option to keep the computer awake while it works.

GPhotosUnlimitedDesktop is a native program, in Rust, to back up, download, organize and compare Google Photos libraries on Windows, macOS and Linux, in ten languages.

**Unofficial.** It is not made or supported by Google, uses an undocumented protocol and may be against Google's terms. Quota recovery is experimental. Only part of it was confirmed on live accounts, and the Linux and macOS versions were tested automatically but not yet used by hand. Start with files you can lose, and read [what works and what does not](https://github.com/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop/blob/main/docs/LIMITATIONS.md).

| System | File |
| --- | --- |
| Windows 10 or 11 x64 | `windows-x64-setup.exe`, or the portable ZIP |
| macOS, Apple silicon | `macos-arm64.zip` |
| macOS, Intel | `macos-x86_64.zip` |
| Linux x64 | `linux-x86_64.tar.gz` |

The packages are **not signed**, because certificates are paid:

- **Windows**: if SmartScreen appears, choose *More info > Run anyway*.
- **macOS**: open it once, then allow it in *System Settings > Privacy & Security > Open Anyway*.
- **Linux**: unpack and run `./install.sh`.

If you have 1.0.0 or 1.0.1, the program finds this version by itself and installs it after you agree.

Each file has a `.sha256` to check the download with. See the [list of changes](https://github.com/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop/blob/main/CHANGELOG.md).
