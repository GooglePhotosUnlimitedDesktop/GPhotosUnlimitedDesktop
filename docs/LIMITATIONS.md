# Status and limitations

*Implemented*: written and covered by automated tests with a simulated server.
*Experimental*: also depends on unconfirmed server behavior. Offered by
default, never chosen by default: uploads start in original quality, which uses
storage.
Few things were confirmed on live Google accounts, by one person in December
2026; the table says which. **Start with files you can lose.**

| Feature | Status |
| --- | --- |
| Sign-in by hand | Confirmed with one live account |
| Sign-in with a browser window | Tested up to Google's sign-in page, on Windows with Edge |
| Estimated time of a recovery | Calculation and measurement tested with a made-up account only |
| Several accounts | Two live accounts used side by side |
| Library: listing and thumbnails | Confirmed with one live account |
| Library: search, filters, albums, favorites, archive, trash, restore | Implemented, unvalidated |
| Uploads, downloads, transfer center | Worked live for one recovered video; otherwise unvalidated |
| Folder backup, watching, schedules, doctor | Implemented, unvalidated |
| Replicate | Implemented, unvalidated |
| Storage audit | Implemented, unvalidated |
| Duplicate finder, metadata studio, clean copies | Implemented, local only |
| Uploads that do not use storage | Experimental |
| Quota recovery, marked copies | Experimental. One live video up to the review; the automatic mode and the trash only on a simulated server |
| Deleting recovered originals forever | Experimental, off by default |
| Updates from GitHub | The portable version replaced itself on Windows, from a local server; the installer is tried by the release build; Linux and macOS only in automated tests |
| Notification area | Implemented on Windows and macOS, tried by hand only on Windows; not on Linux, where closing the window quits |
| Sounds, staying awake | Played and accepted by Windows; on Linux and macOS never tried |
| Start with the system | Implemented, not tried after a real restart |
| Command line | Planned |
| Linux and macOS window | Built, tested and opened by CI on Ubuntu x64 and an Intel Mac; not used by hand yet. Apple silicon not tested yet |

## Known limitations

- The protocol is unofficial. It can stop working and its use may be against
  Google's terms. Accounts can be restricted.
- "Unlimited" is not a promise. The program reports what the server says about
  each item and cannot know what Google will do later.
- An item's storage state is unknown when the server sends no accounting for
  it. Unknown items are never treated as free.
- The account's total storage is not available. The audit adds up the items.
- Interrupted uploads start again from the beginning.
- Items cannot be removed from albums, and dates and locations on the server
  cannot be changed. Metadata Studio works on local copies.
- Of items kept in *Storage saver* only the compressed file can be downloaded,
  replicated or recovered. It is proven by its structure, resolution and length,
  because the server's fingerprint is of another file. The resolution and length
  of eleven videos served to one live account matched what was listed; the
  recovery of such items itself ran only on a simulated server.
- Edited items, motion photos and items in shared albums are not recovered.
- WebP and Matroska files cannot carry a marker. Clean copies and metadata
  corrections are written for JPEG only.
- Visual similarity only suggests. Nothing is selected or deleted by it.
- Signing in without copying a cookie needs Chrome, Edge, Brave, Vivaldi or
  Chromium. With other browsers it is done by hand.
- The estimated time does not know the limits Google may apply.
- The packages are not signed, so Windows warns and macOS blocks them until you
  allow them; see [Install](../README.md#install).
- Only installed copies update themselves: the Windows installer and portable
  ZIP, the Linux archive and the macOS application once it was moved to
  *Applications*. A copy built from the source opens the download page.
- After an update, macOS may ask again for access to the saved sign-in, because
  the application is not signed by an Apple developer.
- Eight of the ten languages were not reviewed by native speakers.
- The Windows program and installer have one icon for both themes, since
  Windows does not switch it. The title bar and the notification area do.
