# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- Desktop window with 13 pages, four themes, English and Brazilian Portuguese.
- Several accounts with isolated queues, settings, history and credentials.
- Library with search, filters, albums, favorites, archive, trash and restore.
- Uploads and downloads with resume, integrity checks and adaptive limits.
- Folder backup with watching, schedules, filters and verified local cleanup.
- Quota recovery (experimental): a trial per account, two storage checks, byte
  comparison, metadata restoration and a review before trashing.
- Storage watchdog that suspends only the affected account.
- Backup Doctor, storage audit, replication, duplicate finder, metadata studio
  and clean copies for sharing.
- Notification area, system notifications and optional start with the system.
- Uploads in order, by name or by date, and albums created from folders.
- Material 3 interface: baseline colors in light, dark and pure black, Roboto,
  Material Symbols and the components of `gpui-kit-material`.
- Library grid that keeps the shape of each photo, and a navigation that
  shrinks to icons in narrow windows.
- New program icon, with light and dark versions that follow the theme in the
  title bar and in the notification area.
- Starting with the system on Linux.
- Scripts, portable package, installer and continuous integration.
- Linux and macOS: the window is built and opened by continuous integration,
  with packages for both.

### Changed

- Jumping far into a large library is about 40 times faster.

### Fixed

- Dialogs that ask for options show their buttons again.
- Transfers paused by an expired sign-in always say why.
- A refused sign-in says why, and the instructions are no longer cut.
