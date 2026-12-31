# Transfer engine

Uploads, downloads, replication and recovery share one queue on disk.

## Limits

| Setting | Automatic | Custom | Unlimited |
| --- | --- | --- | --- |
| Parallel downloads, uploads, operations | Starts from the hardware and grows while work succeeds | The user's number | No ceiling until the server refuses |
| Download and upload speed | - | Bytes per second | Default |

There is no built-in maximum. When the server answers with a rate limit the
allowance is halved, also in *Unlimited*; the program does not try to work
around limits set by the server. Three failures in a row, of the server or the
line, take a fifth away; a single one is about its item and slows nothing. Changes apply while transfers run. The queue
starts nothing new when the system is short of memory.

Recoveries of small files mostly wait for answers, so as many run at once as
the three limits allow together. Those that wait only for time to pass do not count.

## While it works

- **Sounds**: one for the end, one for each item (off by default) and one when
  something needs the user. They are made from tones in the program. Windows
  plays them directly, macOS through `afplay`, Linux through `pw-play`, `paplay`
  or `aplay`, whichever is there.
- **Staying awake** (off by default): the system does not go to sleep by itself
  while something runs or is queued. The screen may turn off.

## Guarantees

- **Streaming**: files are never loaded whole, whatever their size.
- **Resume**: downloads continue from the last byte when the server supports
  ranges. Uploads start again, since no session resume is known.
- **Integrity**: a download gets its final name only after its size and SHA-1
  match. A file that Google compressed has no hash to match: it is downloaded in
  one piece and proven as [described here](QUOTA_RECOVERY.md#items-that-google-keeps-compressed). Files being changed by another program wait.
- **Own connection**: every file has one, over HTTP/1.1. The upload host allows
  1 MiB on its way per HTTP/2 connection, shared by all its files, which is some
  5 MB/s in total from far away. A download of 64 MiB or more uses four, one per
  part; the SHA-1 of the whole file is still checked. A connection counts as
  lost after two minutes in which nothing moves, never for being slow. The user's
  speed limit is not silence.
- **Pause and cancel** act between chunks of 256 KiB.
- **Restart**: interrupted transfers continue. An upload whose commit was
  unclear is looked up by content before anything is sent again.
- **Errors**: temporary ones are retried later, those from outside for longer
  (no network or too many requests for about a day, a failing server for a few
  hours); the history of attempts is kept
  for Backup Doctor.

## Order and albums

By default several files go at once, in no fixed order. An upload or a backup
folder can ask for an order, by name (`2` before `10`) or oldest first: its
files then go one at a time, and a failed one holds those after it. Google
Photos still sorts its timeline by capture date.

Files can also go to an album, named by hand, after their folder or after the
path from the chosen folder. Missing albums are created. Google Photos has no
folders inside albums, so the path is the title: `Course / CSS / Grid`. The
library shows such titles as folders inside folders, sorted by name in an open
album with `2` before `10`, and a download by album makes the folders again.

## Storage watchdog

An upload in the experimental mode is read back from the library. If the server
charged it, the mode is suspended on that account and the user is told. An item
without accounting information is reported as unknown, not as free.
