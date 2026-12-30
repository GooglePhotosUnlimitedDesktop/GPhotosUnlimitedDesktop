# Comparison with Jigar-Morphe

[Jigar-Morphe](https://github.com/official-Arvind/Jigar-Morphe) v1.15.0
(`c2d2d2672f3f`) is a set of patches that run inside the Android Google Photos
application. GPhotosUnlimitedDesktop is a desktop program that talks to the server. Only
behavior was studied: Jigar-Morphe is GPL-3.0 with additional terms, and none
of its code, text or names is used here.

| Feature | GPhotosUnlimitedDesktop | Jigar-Morphe | Its advantage | Its limitation | What was improved here |
| --- | --- | --- | --- | --- | --- |
| Moving charged items to free copies | Persistent state machine per item, on the server's library | Copies files on the phone and lets the app upload them again | Uses the official app's own upload | Needs the phone and its media index | No device, no copy visible to the user |
| Batch size | No fixed size; limited by the user's cache and concurrency settings | Fixed batches of 50 | Predictable | Slow for large libraries | Continuous flow: the next item starts when space is free |
| Trial before the batch | One item per account goes through both checks before the rest starts | First item alone, until any job was once free | Simple | One success is shared by all accounts and never expires | Bound to account, options and protocol revision; expires; dropped on a new session or a contrary result |
| Quota check | Two checks separated by a stabilization time | Reads the local database after 60 s | Fast | A missing value is read as zero | Missing means unknown, and unknown stops the item |
| Contradicting checks | Item ended, original kept; account suspended after three in a row | Not treated | - | - | Suspension with a reason; only the user lifts it |
| Watchdog | Per account, for uploads and recovery | One global stop | Safe | One account stops all others | Isolated |
| Free space | Reserve automatic (5 % of the disk, 1 to 20 GiB) or custom; unknown space starts nothing | Fixed 1.5 GB; unknown space means unlimited | Simple | Can fill the disk | Reservations before writing, per account and global limits |
| Upload integrity | Copy proven before sending; server copy downloaded again and compared (default) | None | Less traffic | Corruption would go unnoticed | Byte-level proof before any trash request |
| Metadata | Date, location, favorite, archive, caption and albums compared; gaps block the trash request | Not restored | - | Albums and favorites are lost | Restored or the original stays |
| Trash | One item per request, sent once, result read from the library | A group is marked done when the request succeeds | Few requests | Partial success is not seen | Per-item reconciliation, never repeated alone |
| Marking a file | JPEG, PNG, GIF, ISO BMFF on a copy, streamed, proven reversible | Also WebP and Matroska, in place | More formats | No proof afterwards | Off by default, never touches the original |
| Backup doctor | Cause, advice, attempts, last and next attempt; retry one, a cause or all; history kept | Reasons by code, retry | Sees the official app's errors | Phone only | Also checks session, index, disk and backed-up folders |
| Storage audit | Measured, estimated and unknown figures apart; per account and global; export | Charged, free and estimated | Shows the account's total | Estimates mixed with measures | See the limitation below |
| Clean share | JPEG only; anything else is refused | JPEG, partial PNG and WebP | More formats | Unsupported files are shared unchanged | Verified result, never a silent fallback |
| Background work | Notification area, notifications, optional start with the system | Foreground service | Survives the app being closed | Restarts every 15 minutes | Queue on disk, resumed at start |

Not carried over:

- The account's total storage. It is not in the mobile protocol as known; it
  would need a browser session, which this program does not use.
- Anything specific to Android: device identity patches, GmsCore, camera
  folders, side-by-side installation.
