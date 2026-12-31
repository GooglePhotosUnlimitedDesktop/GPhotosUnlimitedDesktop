# Quota recovery

**Status: experimental.** On a live account, one video went from the download to
the review, with a copy that Google reported as free in both checks. The
automatic mode, the trash and what follows ran only on a simulated server. It
replaces items that use storage with copies that, according to the server, do
not. It depends on server behavior that Google does not promise.

It is available by default and never starts by itself; *Settings > Allow
experimental features* turns it off. Try it first on a
dedicated account with files you can lose.

## Why a marked copy is needed

The server recognizes content by SHA-1. Sending identical bytes returns the
existing item, so nothing changes. An optional setting adds a small marker that
decoders ignore to a **temporary copy** (JPEG, PNG, GIF, MP4/MOV/HEIC family).
The program proves that removing the marker gives back the original, byte for
byte. The original file is never changed. Without this option recovery ends in
*needs attention* and keeps the original.

## Items that Google keeps compressed

For an item in *Storage saver* the library lists the SHA-1 of the file that was
sent once, but the server hands out another file, which it made. Neither that
hash nor the listed size match it. Such a file is accepted only when

- all announced bytes of one single answer arrived;
- it is whole: the structure of a video ends exactly at the last byte, and a
  picture decodes to its end;
- it has the resolution the library lists, and a video its length, within one
  second. Something that is not listed proves nothing and ends the item.

A place that the library lists and the file lacks is written into the temporary
file. From there on every check is the usual one, against the bytes that were
downloaded. The copy is as good as what Google serves today; the original was
already gone. *Include compressed items* leaves them out.

## Steps

```text
Pending -> Scheduled -> Downloading -> Downloaded -> IntegrityVerified
 -> Uploading -> Uploaded -> RemoteVerifying -> QuotaVerifying
 -> MetadataRestoring -> Stabilizing -> ReadyForReview
 -> TrashRequested -> OriginalTrashed -> RemoteRemovalVerified
 -> CleaningLocalCache -> Completed
```

Any step can end in *Failed*, *NeedsAttention* or, before the trash request,
*Cancelled*. Each change is written to disk before the next step.

1. **Scan**: read-only. Items that would lose something are excluded with the
   reason: edited, motion photo, shared album, not owned, unknown quota, etc.
2. **Trial**: the first item of an account goes through everything alone. The
   result is valid for that account, those options and that protocol revision,
   for a limited time (6 h by default). A new session needs a new trial, and so
   does the next item after one that went wrong.
3. **First check**: exists, right key, right content, right size, not trashed,
   accounting present and free. By default the server's copy is downloaded and
   compared.
4. **Metadata**: favorite, archive, caption and albums are restored. A lost
   date or location cannot be restored, so the original stays. The server reads
   both from the file some time after it arrived; that is waited for, up to
   three hours, while other items go on. For videos it was seen to take
   longer than ten minutes.
5. **Second check**, in the modes with two, after a stabilization time (120 s by
   default). A
   contradiction ends the item, and its original stays.
6. **Review**, unless trashing was authorized for exactly this selection.
   *See proof* asks the server about one copy at that moment and changes
   nothing.
7. **Trash**: `may_trash_original` is the only gate. It asks for everything that
   the mode checks. Anything missing or different blocks it. The last step before the request is a lookup of the
   copy by its content; if the server no longer has it, the item
   ends and the original stays. The same is asked before deleting forever,
   and then the original is also restored from the trash.
8. **Confirmation**: the request is sent once and the library is read to learn
   the result. An unclear result is never repeated automatically.
   The copy is then checked again; unless it is still there and free, the
   original is restored. The watchdog does the same, once, if a copy starts to
   cost storage later.

An item that stopped after its copy was uploaded can be selected again: the new
recovery goes on from that copy instead of making a second one, when it is still
in the library and was made with the same options. Every check is made again,
and the content is always compared.

## Modes

| Mode | Checks | The original |
| --- | --- | --- |
| 1 | none | deleted forever |
| 2 | none | in the trash |
| 3 | one | deleted forever |
| 4 | one | in the trash |
| 5 | two | deleted forever |
| 6 | two | in the trash |
| 7 (default) | two | stays until the review |

- **No check** asks that the copy arrived: the server lists it with the hash and
  size of the file that was sent, and has its date, place, caption and albums. It
  is not downloaded again and its cost may be unknown.
- **One check** also downloads the copy, compares every byte and asks once
  whether it is free. **Two checks** ask again after the stabilization time.
- In every mode, a copy that is known to be charged keeps its original, the copy
  is looked up by its content right before the trash and before the deletion,
  and the first item of an account, or the next one after a failure, goes
  through both checks.
- With no or one check a charge that comes late is noticed late. An original
  that was deleted forever does not come back; the copy stays.
- Choosing mode 1, 3 or 5 shows a warning. Without a yes, 2, 4 or 6 is taken.
- The mode covers one selection and returns to 7 after it starts. The temporary
  files on the computer are removed in all of them.

## When an item goes wrong

Only that item stops. Its original stays in the library, or comes back from the
trash, and the next item is tried alone, as a new trial. A charged copy also
stays in the library, beside its original, until the user removes it. That is
why there is a limit; recovery stops on the account, until the user allows it
again, after:

- three items in a row that were charged, changed their cost, could not be told
  apart, lost their copy or gave an unclear answer to a trash or delete request;
- three copies that were charged after their recovery had ended well, whatever
  went well in between;
- one answer that makes no sense, or one original that could not be confirmed
  to be out of the trash after its copy failed.

Free uploads stop too when the limit is reached by charges. A charged *upload*
of the experimental mode, outside recovery, still stops both at the first one.

## Trash and files

The trash is never emptied. Google keeps items there for a limited time, during
which they still can be restored and may still count against storage.

The downloaded original and the temporary copy are removed from the computer as
soon as they are no longer needed, with or without the option below. Files the
user keeps elsewhere are never touched.

## Keeping the originals (optional)

Off by default. The user chooses a folder, such as an external drive, and every
original is copied there before anything is uploaded, then read back from the
drive and compared with the hash Google has. It is read again right before the
old item goes to the trash, and before it is deleted forever. A missing or
changed file keeps the old item. An unplugged or full drive pauses the item.
Nothing in that folder is ever overwritten or removed. A folder that an
automatic backup watches is refused, because it would send everything again.

## Deleting originals forever (sensitive)

Off by default. Modes 1, 3 and 5, chosen for one selection and confirmed before
it starts. After step 8:

1. The library is read again and `may_delete_forever` repeats the checks: the
   original is in the trash and is the reviewed one, and the copy is there, is
   identical, is not charged and has the metadata and albums.
2. One request names only that original. The rest of the trash is not touched.
3. The library is read until the original is gone. An unclear result ends
   the item and is never repeated: a retry ends the recovery and
   leaves the original in the trash.

A retry or a later approval in the review never deletes forever. The request
comes from an open source client and **was not tried on a live account**.

## What is not known

- Whether an item free today stays free.
- Whether the server always reports a later charge in its change feed. The
  watchdog acts on what the library reports.
