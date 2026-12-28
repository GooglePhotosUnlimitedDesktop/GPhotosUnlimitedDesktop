# Temporary storage

Recovery, replication and unfinished downloads need disk space. Space is
reserved before writing.

| Limit | Default |
| --- | --- |
| All temporary files | 10 GiB; can be unlimited |
| Temporary files of one account | None |
| Recovery work in flight | None |
| Free space never used | Automatic: 5 % of the disk, between 1 and 20 GiB; or custom |

- If free space cannot be measured, nothing that needs it starts.
- An item larger than the limit waits for permission to run alone.
- When a limit is reached, the next item waits until another finishes.
- A copy is deleted only when it is no longer the only proof: after the
  server's copy was compared byte by byte, or after the item is completed.
- Files left without an owner are listed in *Settings* and removed only when
  the user asks.
- Finished downloads are not temporary files and are never cleaned.
