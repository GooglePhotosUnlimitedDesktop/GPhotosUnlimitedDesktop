# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [1.1.0] - 2026-12-31

### Added

- *Transfers* comes in pages, with 50 to 500 rows each, and has a search by
  name. Sorting and searching cover the whole list. Before, it ended after 5000.
- Every tab of *Transfers* says how many it has, also *Finished* and also for
  one account.
- Six sounds to choose from: for the end of all transfers, for each item and for
  something that needs you. Each can be turned off.
- *Clear local cache* in *Settings* and in the menu of *Transfers*. It never
  touches files that a transfer still needs.
- *Keep the computer awake* while something is transferred. Off by default.

### Fixed

- Long queues of small files slowed down over time. Each failed answer about a
  single item lowered the number of parallel transfers of everything, and small
  files rarely raised it again.
- The notice that all transfers finished was never shown. It now also says when
  some stopped with a problem.
- The test file of a connection measurement could stay in the cache on Windows.

## [1.0.5] - 2026-12-31

### Fixed

- An item whose recovery stopped after its copy was uploaded, and that was then
  selected again, got a second copy. The new recovery now goes on from the
  first copy, and makes every check of it again.
- *Try again* on such an item failed with "The local database could not be
  used", and *Remove from list* kept it. The older entry now leaves the list of
  problems as soon as a newer recovery of the same item takes its place.

## [1.0.4] - 2026-12-30

### Fixed

- Videos with a place no longer end with "Not all details could be kept". The
  server lists the place of a new video more than ten minutes after the video,
  and the recovery gave up after about nine. It now waits up to three
  hours, while other items go on.
- An upload that the server took whole and then did not accept is sent once
  more before the item fails. The answer's status is written to the log.
- Cancelling a long queue happens at once. Before, it went item by item, new
  ones started meanwhile, and those were listed as problems. Items left like
  that are now listed as cancelled.
- One recovery that was finishing no longer stops the cancelling of the others.

## [1.0.3] - 2026-12-30

### Fixed

- Items that Google keeps compressed (*Storage saver*) can be recovered,
  downloaded and replicated. Before, each one was downloaded and then refused,
  because Google lists the fingerprint of the file that was sent once but serves
  another one. They are now proven by their structure, resolution and length.
- Copies uploaded in *Storage saver* during a recovery were always refused,
  because the server lists a size of its own for them.
- A replicated compressed item is marked as favorite or archived under the
  fingerprint it has in the target account.
- A download whose format Google changed gets the right extension.

### Added

- *Include compressed items* in the options of quota recovery, on by default.
- A place that is missing in the file Google serves is written into the copy.

## [1.0.2] - 2026-12-30

### Added

- Signing in without copying anything: the program opens Google's page in a
  separate window of a browser of this computer, waits for the sign-in there,
  takes the one-time token, closes the window and deletes what it kept. The way
  by hand stays.
- An estimate of how long a quota recovery takes in each mode, from the number
  and the size of the items and a short measurement of the connection. Each mode
  says how it compares with the others in time.
- Quota recovery has seven modes on a slider: no, one or two checks, each ending
  in the trash or in deletion forever, and one that waits for the review. They
  replace the switches for the automatic mode and for deleting forever.
- A warning when a mode that deletes forever is chosen. Without a yes, the mode
  with the same checks that uses the trash is taken.

### Changed

- Modified copies are uploaded by default, because Google gives the old item
  back for an identical file.
- Tables show the columns there is room for and put the rest below the name, so
  nothing is cut on the right.
- The window can be as small as 256 x 144. Small windows have the navigation in
  a drawer and scroll as a whole. Every page is tested from there to 7680 x 4320.

## [1.0.1] - 2026-12-29

### Changed

- Quota recovery skips an item that goes wrong, such as one whose copy is
  charged, and tries the next one. The old item stays in the library. It stops
  for the account only after three failures in a row, or three copies charged
  later, because a charged copy takes storage beside its original.
- Temporary files of a skipped item are removed at once.

## [1.0.0] - 2026-12-29

### Added

- The program looks for new versions on GitHub, at the start and once a day,
  and installs one after a yes: it downloads the package, compares its size and
  SHA-256, tries the new program, replaces the old one and opens again.
- Quota recovery can show, and so recover, only photos or only videos.
- The licenses of all libraries, in every package.
- Desktop window with 14 pages and four themes.
- Ten languages: English, Brazilian Portuguese, Spanish, French, German,
  Indonesian, Russian, Hindi, Simplified Chinese and Japanese, each with its own
  plurals, number separators and date order. The last eight were not reviewed by
  native speakers yet.
- Transfers show how long the work has taken, how much time is left and when it
  should end, and, once it is over, how long it really took. Each transfer has
  its own time. Pauses and waiting in the queue do not count.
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
- Quota recovery can delete the old items forever after the trash. Off by
  default, chosen for each selection.
- A star on every photo of the library, and a button that shows only the
  favorites.
- Recovery shows the proof of each copy, asked from Google while you look: both
  pictures, the comparison, the storage checks, what was kept and where the old
  item is.
- A button that selects only 10 small items for a first recovery, and a warning
  before starting with many when nothing was recovered yet.
- Albums named after their path open as folders inside folders in the library,
  and a download by album makes those folders again.
- A page about the program: version, project, privacy and licenses.
- Recovery can keep every original in a folder or on an external drive. Off by
  default.
- Recovery has one switch for running by itself to the end, and the copies of
  many items can be checked at once.
- Completed, cancelled or failed transfers and recoveries can be cleared from
  the lists, by kind or one by one. What is not settled stays, and the copies
  are still watched.
- Starting with the system on Linux.
- Scripts, portable package, installer and continuous integration.
- Linux and macOS: the window is built and opened by continuous integration,
  with packages for both.

### Changed

- Each account keeps its pages: a scan, a selection or a choice is still there
  after switching to another account and back. Switching reads the library.
- The quota scan shows what is known at once, and completes it with what
  changed on the server.
- Reports use a connection of their own and compare indexes only. The pages no
  longer wait for them, also with 100 000 photos in an account.
- Pages that are not shown read nothing, the window is not drawn again while
  nothing changes, and fewer pictures are kept in memory.
- Experimental features are allowed by default. Uploads still start in original
  quality, and quota recovery still asks for a review.
- The program is called GPhotosUnlimitedDesktop, like its repository. The data,
  sign-ins and settings kept under the former name move on the first start.
- Jumping far into a large library is about 40 times faster.

### Fixed

- Quota recovery scrolls as a whole in a low window, where its options were left
  with a strip that hid them.
- The button that folds the sidebar answers to the mouse on Windows. It was on
  the title bar, where a press moves the window; it is now at the top of the page.
- An original never stays in the trash for a copy that is not free: the copy is
  checked again right after the trash, and the watchdog brings the original
  back if Google starts to charge later.
- Nothing is trashed without the byte by byte comparison, whatever the options.
- A place corrected by hand in Google Photos is compared too. A copy that would
  show another place does not replace the original.
- A connection that is down for hours no longer makes a batch give up.
- The recovery page scrolls as a whole in a small window, which had no room left
  for its lists.
- Recovery waits for the server to read the date and place of a copy, which
  takes it a while with large videos, instead of stopping. Stopped items can be
  tried again from the same page, and go on from the copy already sent.
- An upload that took more than two minutes was cut and started over, so large
  files never arrived. It is now only given up when nothing moves.
- Each file has a connection of its own. The files of an account shared one,
  which the server limits to a few megabytes per second for all of them. Large
  downloads use four, and more files go at once from the start.
- Recovery asks the server itself for the copy right before the old item is
  trashed or deleted, and brings it back from the trash if the copy is gone.
- A recovery of more than 5000 items no longer hides the ones to review.
- The star and the box of a photo no longer vanish when the pointer is on them,
  and the star is drawn like the other icons, filled for favorites.
- The rows of the library list and of the duplicates fill the page.
- The text and the box of a table row are on the same line.
- The Doctor explains the number over its icon: recoveries to review, and
  stopped transfers of other accounts.
- Recovery no longer offers items that are already being recovered.
- What is selected while a change runs stays selected, and so do files added
  while an upload starts.
- Another filter shows the library from the top.
- The number over Transfers no longer hides its icon in the narrow navigation.
- Sentences agree with their number, such as "1 item".
- The storage report no longer blocks the library, which looked empty and did
  not answer to F5 in accounts with many albums.
- Photos show the date they were taken. The time zone was read in the wrong
  unit, which moved dates by months, also in the folders of downloads by date.
- Albums list their photos, and recovery no longer leaves out every photo that
  is in an album.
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
