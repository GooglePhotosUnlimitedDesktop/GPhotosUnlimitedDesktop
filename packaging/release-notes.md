**New in 1.0.3:**

- **Compressed items work.** Items that Google keeps in *Storage saver* can be recovered, downloaded and replicated. Before, each one ended with "The content does not match Google's fingerprint".
- They are proven by structure, resolution and length before anything is uploaded. When that is not possible, nothing is changed.
- Recovery copies in *Storage saver* are no longer refused for their size.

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
