# Protocol

The program uses the unofficial mobile protocol of Google Photos. Google does
not document or support it and may change it at any time. **Status:
unvalidated.** It is implemented from open source projects and tested against a
simulated server; this project has not confirmed it on a live account.

## Operations

| Operation | `PhotosApi` | Notes |
| --- | --- | --- |
| Library | `sync_state`, `initial_page`, `delta_page` | Pages with resume tokens, then changes since a token |
| Lookup by content | `find_by_hash` | SHA-1 |
| Upload | `upload`, `commit` | Bytes first, then one commit |
| Download | `download_urls`, `open_download` | Resumes with a range request |
| Thumbnails | `thumbnail` | |
| Albums | `create_album`, `add_to_album` | |
| Trash | `trash`, `restore`, `delete_forever` | By dedup key. The last one was taken from `gpmc` and only acts on items already in the trash here |
| Properties | `set_favorite`, `set_archived`, `set_caption` | By dedup key |

No request is known for: resuming an upload session, removing an item from an
album, changing the date or location, or reading the account's total storage.

## Rules of the client

- HTTP 200 is not success. Bodies are decoded strictly: a known field with an
  unexpected type is an error, and library rows that cannot be read are counted
  and reported by Backup Doctor.
- Reads are retried up to 5 times with exponential delay and jitter, up to 60
  s. A delay asked for by the server is a minimum. Rate limits also reduce the
  number of parallel operations.
- A commit, trash or delete request is sent once. After an unclear answer the caller
  asks the server what happened.
- Redirects are not followed, TLS is always verified, download addresses must
  be HTTPS on known hosts, and answers have a size limit.
- An expired session is renewed once; a rejected one pauses only its account.
- `PROTOCOL_REVISION` changes with the protocol code and invalidates earlier
  recovery trials.
