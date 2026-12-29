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
- Library tiles say whether an item is free, what it takes from the quota, or
  that Google did not say; and a filter for free items.
- Library order "Recently uploaded", with the upload date, whatever the date of
  the photo.
- Starting with the system on Linux.
- Scripts, portable package, installer and continuous integration.
- Linux and macOS: the window is built and opened by continuous integration,
  with packages for both.

### Changed

- Experimental features are allowed by default. Uploads still start in original
  quality, and quota recovery still asks for a review.
- The program is called GPhotosUnlimitedDesktop, like its repository. The data,
  sign-ins and settings kept under the former name move on the first start.
- Jumping far into a large library is about 40 times faster.

### Fixed

- The taskbar and the window switcher show the name of the program.
- Photos are selected with their box again.
- Pausing or cancelling an upload no longer waits for a slow server.
- Boxes in table rows are no longer cut.
- Keyboard shortcuts work after the focused control disappears.
- Buttons and options no longer overlap or leave narrow windows, and the notice
  of quota recovery no longer pushes its button out of any window.
- Adding an account can be cancelled, and Enter signs in.
- Exporting, refreshing and checking again say when they are done, and notices
  no longer cover the buttons of the page.
- Thumbnails that failed to load are tried again.
- Changing the account in the overview and the transfers never shows late
  numbers of the previous one.
- Every step of a recovery is translated, and switches have names for screen
  readers.
- Dialogs that ask for options show their buttons again.
- Transfers paused by an expired sign-in always say why.
- A refused sign-in says why, and the instructions are no longer cut.
