# Status and limitations

*Implemented*: written and covered by automated tests with a simulated server.
*Experimental*: also depends on unconfirmed server behavior. Offered by
default, never chosen by default: uploads start in original quality, which uses
storage.
Few things were confirmed on live Google accounts, by one person in December
2026; the table says which. **Start with files you can lose.**

| Feature | Status |
| --- | --- |
| Sign-in | Confirmed with one live account |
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
| Notification area | Implemented on Windows and macOS, tried by hand only on Windows; not on Linux, where closing the window quits |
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
- Edited items, motion photos and items in shared albums are not recovered.
- WebP and Matroska files cannot carry a marker. Clean copies and metadata
  corrections are written for JPEG only.
- Visual similarity only suggests. Nothing is selected or deleted by it.
- Signing in requires copying a cookie by hand.
- The packages are not signed, so Windows warns and macOS blocks them until you
  allow them; see [Install](../README.md#install).
- Eight of the ten languages were not reviewed by native speakers.
- The Windows program and installer have one icon for both themes, since
  Windows does not switch it. The title bar and the notification area do.
