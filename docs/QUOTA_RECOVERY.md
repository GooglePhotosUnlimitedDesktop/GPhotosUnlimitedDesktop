# Quota recovery

**Status: experimental, not validated on a live account.** It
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
   for a limited time (6 h by default). A new session needs a new trial.
3. **First check**: exists, right key, right content, right size, not trashed,
   accounting present and free. By default the server's copy is downloaded and
   compared.
4. **Metadata**: favorite, archive, caption and albums are restored. A lost
   date or location cannot be restored, so the original stays.
5. **Second check** after a stabilization time (120 s by default). A
   contradiction suspends recovery on the account.
6. **Review**, unless trashing was authorized for exactly this selection.
7. **Trash**: `may_trash_original` is the only gate. Anything missing, unknown
   or different blocks it.
8. **Confirmation**: the request is sent once and the library is read to learn
   the result. An unclear result is never repeated automatically.

The trash is never emptied. Google keeps items there for a limited time, during
which they still can be restored and may still count against storage.

## What is not known

- Whether an item free today stays free.
- Whether the server always reports a later charge in its change feed. The
  watchdog acts on what the library reports.
