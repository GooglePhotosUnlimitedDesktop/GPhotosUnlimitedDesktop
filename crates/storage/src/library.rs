use crate::{Db, Result, now_ms};
use domain::{AccountId, Album, AlbumSharing, MediaItem, MediaKind, Origin, QuotaState};
use rusqlite::types::Value;
use rusqlite::{OptionalExtension as _, Row, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncState {
    pub sync_token: String,
    pub resume_token: String,
    /// The first full read finished.
    pub initialized: bool,
    /// Rows that could not be read since the last full read.
    pub undecoded: u64,
    pub synced_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortBy {
    #[default]
    Newest,
    Oldest,
    /// Last sent to the account first, whatever the date of the photo.
    Uploaded,
    Largest,
    Smallest,
    Name,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaFilter {
    pub search: String,
    pub kind: Option<MediaKind>,
    pub year: Option<i32>,
    pub month: Option<u32>,
    /// Only what is in one of these albums. Empty for the whole library.
    pub collections: Vec<String>,
    pub favorites: bool,
    /// `None` shows archived items together with the others.
    pub archived: Option<bool>,
    pub trashed: bool,
    /// Only items that cost storage.
    pub charged: bool,
    /// Only items the server reports as free.
    pub free: bool,
    pub quota_unknown: bool,
    pub min_size: Option<u64>,
    pub sort: SortBy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Breakdown {
    pub label: String,
    pub items: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuotaReport {
    pub items: u64,
    pub charged_items: u64,
    pub charged_bytes: u64,
    pub free_items: u64,
    pub unknown_items: u64,
    pub photos: u64,
    pub videos: u64,
    /// Sizes of the files behind each group, as listed by the server.
    pub charged_file_bytes: u64,
    pub free_file_bytes: u64,
    pub unknown_file_bytes: u64,
    /// Already in the trash, but charged until it is emptied.
    pub trashed_charged_bytes: u64,
    pub by_month: Vec<Breakdown>,
    /// An item in two albums counts in both.
    pub by_album: Vec<Breakdown>,
    pub by_kind: Vec<Breakdown>,
    pub by_format: Vec<Breakdown>,
    pub by_year: Vec<Breakdown>,
}

impl QuotaReport {
    /// Joins the numbers of another account.
    pub fn add(&mut self, other: Self) {
        for (total, more) in [
            (&mut self.items, other.items),
            (&mut self.charged_items, other.charged_items),
            (&mut self.charged_bytes, other.charged_bytes),
            (&mut self.free_items, other.free_items),
            (&mut self.unknown_items, other.unknown_items),
            (&mut self.photos, other.photos),
            (&mut self.videos, other.videos),
            (&mut self.charged_file_bytes, other.charged_file_bytes),
            (&mut self.free_file_bytes, other.free_file_bytes),
            (&mut self.unknown_file_bytes, other.unknown_file_bytes),
            (&mut self.trashed_charged_bytes, other.trashed_charged_bytes),
        ] {
            *total += more;
        }
        let by_time = |a: &Breakdown, b: &Breakdown| b.label.cmp(&a.label);
        let by_size = |a: &Breakdown, b: &Breakdown| b.bytes.cmp(&a.bytes);
        join(&mut self.by_month, other.by_month, by_time);
        join(&mut self.by_year, other.by_year, by_time);
        join(&mut self.by_album, other.by_album, by_size);
        join(&mut self.by_kind, other.by_kind, by_size);
        join(&mut self.by_format, other.by_format, by_size);
    }
}

fn join(groups: &mut Vec<Breakdown>, more: Vec<Breakdown>, order: impl Fn(&Breakdown, &Breakdown) -> std::cmp::Ordering) {
    for group in more {
        match groups.iter_mut().find(|known| known.label == group.label) {
            Some(known) => {
                known.items += group.items;
                known.bytes += group.bytes;
            }
            None => groups.push(group),
        }
    }
    groups.sort_by(order);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownUpload {
    pub path: String,
    pub size: u64,
    pub modified_at_ms: i64,
    pub sha1_hex: String,
    pub media_key: String,
    pub unmetered: bool,
}

/// Fields that are shown but never queried.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Extra {
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<String>,
    tz: i64,
    edited: bool,
    motion: bool,
    original: bool,
    w: Option<u32>,
    h: Option<u32>,
    dur: Option<i64>,
    lat: Option<f64>,
    lon: Option<f64>,
    make: Option<String>,
    model: Option<String>,
}

const COLUMNS: &str = "media_key, dedup_key, canonical, collection_id, file_name, kind, size, quota, origin, taken_at, uploaded_at, \
                       trashed_at, archived, favorite, locked, extra";

fn media(row: &Row<'_>) -> rusqlite::Result<MediaItem> {
    let extra: String = row.get(15)?;
    let extra: Extra = serde_json::from_str(&extra)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(15, rusqlite::types::Type::Text, Box::new(error)))?;
    Ok(MediaItem {
        media_key: row.get(0)?,
        dedup_key: row.get(1)?,
        is_canonical: row.get(2)?,
        collection_id: row.get(3)?,
        file_name: row.get(4)?,
        kind: MediaKind::from_stored(row.get_ref(5)?.as_str()?),
        size_bytes: row.get::<_, i64>(6)? as u64,
        quota: QuotaState::from_stored(row.get(7)?),
        origin: Origin::from_stored(row.get_ref(8)?.as_str()?),
        taken_at_ms: row.get(9)?,
        uploaded_at_ms: row.get(10)?,
        trashed_at_ms: row.get(11)?,
        is_archived: row.get(12)?,
        is_favorite: row.get(13)?,
        is_locked: row.get(14)?,
        caption: extra.caption,
        timezone_offset_s: extra.tz,
        is_edited: extra.edited,
        is_motion: extra.motion,
        is_original_quality: extra.original,
        width: extra.w,
        height: extra.h,
        duration_ms: extra.dur,
        latitude: extra.lat,
        longitude: extra.lon,
        camera_make: extra.make,
        camera_model: extra.model,
    })
}

fn upsert(transaction: &Transaction<'_>, account: &AccountId, items: &[MediaItem]) -> Result<()> {
    let mut statement =
        transaction.prepare_cached("INSERT OR REPLACE INTO media VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)")?;
    for item in items {
        let extra = serde_json::to_string(&Extra {
            caption: item.caption.clone(),
            tz: item.timezone_offset_s,
            edited: item.is_edited,
            motion: item.is_motion,
            original: item.is_original_quality,
            w: item.width,
            h: item.height,
            dur: item.duration_ms,
            lat: item.latitude,
            lon: item.longitude,
            make: item.camera_make.clone(),
            model: item.camera_model.clone(),
        })?;
        statement.execute(params![
            account.as_str(),
            item.media_key,
            item.dedup_key,
            item.is_canonical,
            item.collection_id,
            item.file_name,
            item.kind.as_str(),
            item.size_bytes as i64,
            item.quota.to_stored(),
            item.origin.as_str(),
            item.taken_at_ms,
            item.uploaded_at_ms,
            item.trashed_at_ms,
            item.is_archived,
            item.is_favorite,
            item.is_locked,
            extra,
        ])?;
    }
    Ok(())
}

impl MediaFilter {
    fn sql(&self, account: &AccountId) -> (String, Vec<Value>) {
        let mut sql = String::from("account_id = ?1");
        let mut values = vec![Value::from(account.as_str().to_owned())];
        let mut bind = |sql: &mut String, clause: &str, value: Value| {
            values.push(value);
            sql.push_str(&clause.replace('?', &format!("?{}", values.len())));
        };
        match self.collections.as_slice() {
            [] => sql.push_str(" AND canonical = 1"),
            [id] => bind(&mut sql, " AND canonical = 0 AND collection_id = ?", id.clone().into()),
            several => {
                // Something in two of the albums is shown once.
                let ids = serde_json::Value::from(several.to_vec()).to_string();
                let trashed = if self.trashed { "> 0" } else { "= 0" };
                let once = format!(
                    " AND canonical = 0 AND media_key IN (SELECT MIN(media_key) FROM media WHERE account_id = @1 AND canonical = 0
                     AND trashed_at {trashed} AND collection_id IN (SELECT value FROM json_each(?)) GROUP BY dedup_key)"
                );
                bind(&mut sql, &once, ids.into());
                // The account, which is bound already.
                sql = sql.replace("@1", "?1");
            }
        }
        sql.push_str(if self.trashed { " AND trashed_at > 0" } else { " AND trashed_at = 0" });
        sql.push_str(" AND locked = 0");
        if !self.search.trim().is_empty() {
            let escaped = self.search.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            bind(&mut sql, " AND (file_name || ' ' || extra) LIKE ? ESCAPE '\\'", format!("%{escaped}%").into());
        }
        if let Some(kind) = self.kind {
            bind(&mut sql, " AND kind = ?", kind.as_str().to_owned().into());
        }
        if let Some((from, to)) = self.year.and_then(|year| period(year, self.month)) {
            bind(&mut sql, " AND taken_at >= ?", from.into());
            bind(&mut sql, " AND taken_at < ?", to.into());
        }
        if self.favorites {
            sql.push_str(" AND favorite = 1");
        }
        if let Some(archived) = self.archived {
            sql.push_str(if archived { " AND archived = 1" } else { " AND archived = 0" });
        }
        if self.charged {
            sql.push_str(" AND quota > 0");
        }
        if self.free {
            sql.push_str(" AND quota = 0");
        }
        if self.quota_unknown {
            sql.push_str(" AND quota IS NULL");
        }
        if let Some(size) = self.min_size {
            bind(&mut sql, " AND size >= ?", (size as i64).into());
        }
        (sql, values)
    }
}

fn period(year: i32, month: Option<u32>) -> Option<(i64, i64)> {
    let start = |year, month| Some(chrono::NaiveDate::from_ymd_opt(year, month, 1)?.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
    match month {
        None => Some((start(year, 1)?, start(year + 1, 1)?)),
        Some(12) => Some((start(year, 12)?, start(year + 1, 1)?)),
        Some(month) => Some((start(year, month)?, start(year, month + 1)?)),
    }
}

impl Db {
    pub fn sync_state(&self, account: &AccountId) -> Result<SyncState> {
        let state = self
            .lock()
            .query_row(
                "SELECT sync_token, resume_token, initialized, undecoded, synced_at FROM sync_state WHERE account_id = ?1",
                [account.as_str()],
                |row| {
                    Ok(SyncState {
                        sync_token: row.get(0)?,
                        resume_token: row.get(1)?,
                        initialized: row.get(2)?,
                        undecoded: row.get::<_, i64>(3)? as u64,
                        synced_at_ms: row.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(state.unwrap_or_default())
    }

    /// Applies one page and the position after it atomically.
    pub fn apply_page(
        &self,
        account: &AccountId,
        items: &[MediaItem],
        albums: &[Album],
        deleted: &[String],
        state: &SyncState,
    ) -> Result<()> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        upsert(&transaction, account, items)?;
        {
            let mut statement = transaction.prepare_cached("INSERT OR REPLACE INTO albums VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for album in albums {
                let sharing = match album.sharing {
                    AlbumSharing::Private => "private",
                    AlbumSharing::Shared => "shared",
                    AlbumSharing::Unknown => "unknown",
                };
                let total = album.total_items as i64;
                statement.execute(params![account.as_str(), album.album_key, album.collection_id, album.title, total, sharing])?;
            }
            let mut statement = transaction.prepare_cached("DELETE FROM media WHERE account_id = ?1 AND media_key = ?2")?;
            for key in deleted {
                statement.execute(params![account.as_str(), key])?;
            }
        }
        transaction.execute(
            "INSERT OR REPLACE INTO sync_state VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![account.as_str(), state.sync_token, state.resume_token, state.initialized, state.undecoded as i64, state.synced_at_ms],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Forgets the index so the next sync reads the whole library again.
    pub fn reset_library(&self, account: &AccountId) -> Result<()> {
        let mut db = self.lock();
        let transaction = db.transaction()?;
        for table in ["media", "albums", "sync_state"] {
            transaction.execute(&format!("DELETE FROM {table} WHERE account_id = ?1"), [account.as_str()])?;
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn list_media(&self, account: &AccountId, filter: &MediaFilter, limit: usize, offset: usize) -> Result<Vec<MediaItem>> {
        let (clause, values) = filter.sql(account);
        let order = match filter.sort {
            SortBy::Newest => "taken_at DESC, media_key",
            SortBy::Oldest => "taken_at, media_key",
            SortBy::Uploaded => "uploaded_at DESC, media_key",
            SortBy::Largest => "size DESC, media_key",
            SortBy::Smallest => "size, media_key",
            // Lessons in an album: "2" before "10". The whole library uses its index.
            SortBy::Name if !filter.collections.is_empty() => "file_name COLLATE NUMBERED, media_key",
            SortBy::Name => "file_name COLLATE NOCASE, media_key",
        };
        // Skipping over keys, which the index has, is much faster than over rows.
        let sql = format!(
            "SELECT {COLUMNS} FROM media WHERE account_id = ?1 AND media_key IN
             (SELECT media_key FROM media WHERE {clause} ORDER BY {order} LIMIT {limit} OFFSET {offset}) ORDER BY {order}"
        );
        let db = self.lock();
        let mut statement = db.prepare_cached(&sql)?;
        let rows = statement.query_map(params_from_iter(values), media)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Number of items and their total size.
    pub fn count_media(&self, account: &AccountId, filter: &MediaFilter) -> Result<(u64, u64)> {
        let (clause, values) = filter.sql(account);
        let sql = format!("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM media WHERE {clause}");
        Ok(self.lock().query_row(&sql, params_from_iter(values), |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)))?)
    }

    pub fn media_by_key(&self, account: &AccountId, media_key: &str) -> Result<Option<MediaItem>> {
        let sql = format!("SELECT {COLUMNS} FROM media WHERE account_id = ?1 AND media_key = ?2");
        Ok(self.lock().query_row(&sql, params![account.as_str(), media_key], media).optional()?)
    }

    /// Every row with this content, album entries included.
    pub fn media_by_dedup(&self, account: &AccountId, dedup_key: &str) -> Result<Vec<MediaItem>> {
        let sql = format!("SELECT {COLUMNS} FROM media WHERE account_id = ?1 AND dedup_key = ?2");
        let db = self.lock();
        let mut statement = db.prepare_cached(&sql)?;
        let rows = statement.query_map(params![account.as_str(), dedup_key], media)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn albums(&self, account: &AccountId) -> Result<Vec<Album>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT album_key, collection_id, title, total_items, sharing FROM albums WHERE account_id = ?1 ORDER BY title COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([account.as_str()], |row| {
                Ok(Album {
                    album_key: row.get(0)?,
                    collection_id: row.get(1)?,
                    title: row.get(2)?,
                    total_items: row.get::<_, i64>(3)? as u64,
                    sharing: match row.get_ref(4)?.as_str()? {
                        "private" => AlbumSharing::Private,
                        "shared" => AlbumSharing::Shared,
                        _ => AlbumSharing::Unknown,
                    },
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Collection ids of the albums that hold this content.
    pub fn collections_of(&self, account: &AccountId, dedup_key: &str) -> Result<Vec<String>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT DISTINCT collection_id FROM media WHERE account_id = ?1 AND dedup_key = ?2 AND canonical = 0 AND trashed_at = 0",
        )?;
        let rows = statement.query_map(params![account.as_str(), dedup_key], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// The same for all content that costs storage, by content, in one pass.
    pub fn charged_collections(&self, account: &AccountId) -> Result<HashMap<String, Vec<String>>> {
        let db = self.lock_reports();
        let mut statement = db.prepare_cached(
            "SELECT DISTINCT m.dedup_key, e.collection_id FROM media m
             CROSS JOIN media e INDEXED BY media_entries ON e.account_id = m.account_id AND e.dedup_key = m.dedup_key
             WHERE m.account_id = ?1 AND m.canonical = 1 AND m.quota > 0 AND e.canonical = 0 AND e.trashed_at = 0",
        )?;
        let mut rows = statement.query([account.as_str()])?;
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        while let Some(row) = rows.next()? {
            out.entry(row.get(0)?).or_default().push(row.get(1)?);
        }
        Ok(out)
    }

    /// Items of `source` whose content `target` does not hold. Content in the
    /// target's trash counts as held: it is never brought back unasked.
    pub fn missing_in(&self, source: &AccountId, target: &AccountId) -> Result<Vec<MediaItem>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM media AS s WHERE account_id = ?1 AND canonical = 1 AND trashed_at = 0 AND locked = 0
             AND NOT EXISTS (SELECT 1 FROM media t WHERE t.account_id = ?2 AND t.dedup_key = s.dedup_key AND t.canonical = 1)
             ORDER BY taken_at DESC"
        );
        let db = self.lock_reports();
        let mut statement = db.prepare_cached(&sql)?;
        let rows = statement.query_map(params![source.as_str(), target.as_str()], media)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// Content present in more than one account: name, size and accounts.
    pub fn shared_content(&self) -> Result<Vec<(String, u64, Vec<AccountId>)>> {
        let db = self.lock_reports();
        let mut statement = db.prepare_cached(
            "SELECT MIN(file_name), MAX(size), json_group_array(DISTINCT account_id) FROM media
             WHERE canonical = 1 AND trashed_at = 0 AND length(dedup_key) = 27
             GROUP BY dedup_key HAVING COUNT(DISTINCT account_id) > 1 ORDER BY 2 DESC",
        )?;
        let mut rows = statement.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let accounts: Vec<String> = serde_json::from_str(row.get_ref(2)?.as_str().unwrap_or("[]"))?;
            let accounts = accounts.into_iter().map(AccountId::from_stored).collect();
            out.push((row.get(0)?, row.get::<_, i64>(1)? as u64, accounts));
        }
        Ok(out)
    }

    pub fn years(&self, account: &AccountId) -> Result<Vec<i32>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT DISTINCT CAST(strftime('%Y', taken_at / 1000, 'unixepoch') AS INTEGER) FROM media
             WHERE account_id = ?1 AND canonical = 1 AND trashed_at = 0 AND taken_at > 0 ORDER BY 1 DESC",
        )?;
        let rows = statement.query_map([account.as_str()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn quota_report(&self, account: &AccountId) -> Result<QuotaReport> {
        // Items in the trash still cost storage until it is emptied.
        const SCOPE: &str = "account_id = ?1 AND canonical = 1";
        let db = self.lock_reports();
        let mut report = db.query_row(
            &format!(
                "SELECT COUNT(*), COALESCE(SUM(quota > 0), 0), COALESCE(SUM(MAX(quota, 0)), 0), COALESCE(SUM(quota = 0), 0),
                 COALESCE(SUM(quota IS NULL), 0), COALESCE(SUM(kind = 'photo'), 0), COALESCE(SUM(kind = 'video'), 0),
                 COALESCE(SUM(CASE WHEN quota > 0 THEN size END), 0), COALESCE(SUM(CASE WHEN quota = 0 THEN size END), 0),
                 COALESCE(SUM(CASE WHEN quota IS NULL THEN size END), 0),
                 COALESCE(SUM(CASE WHEN trashed_at > 0 THEN quota END), 0) FROM media WHERE {SCOPE}"
            ),
            [account.as_str()],
            |row| {
                let number = |index| row.get::<_, i64>(index).map(|value| value as u64);
                Ok(QuotaReport {
                    items: number(0)?,
                    charged_items: number(1)?,
                    charged_bytes: number(2)?,
                    free_items: number(3)?,
                    unknown_items: number(4)?,
                    photos: number(5)?,
                    videos: number(6)?,
                    charged_file_bytes: number(7)?,
                    free_file_bytes: number(8)?,
                    unknown_file_bytes: number(9)?,
                    trashed_charged_bytes: number(10)?,
                    ..Default::default()
                })
            },
        )?;
        let group = |expression: &str, order: &str| -> Result<Vec<Breakdown>> {
            let sql = format!(
                "SELECT {expression} AS label, COUNT(*), SUM(quota) AS bytes FROM media WHERE {SCOPE} AND quota > 0
                 GROUP BY label ORDER BY {order}"
            );
            let mut statement = db.prepare_cached(&sql)?;
            let rows = statement.query_map([account.as_str()], |row| {
                Ok(Breakdown { label: row.get(0)?, items: row.get::<_, i64>(1)? as u64, bytes: row.get::<_, i64>(2)? as u64 })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        report.by_kind = group("kind", "bytes DESC")?;
        report.by_year = group("COALESCE(strftime('%Y', taken_at / 1000, 'unixepoch'), '')", "label DESC")?;
        report.by_month = group("COALESCE(strftime('%Y-%m', taken_at / 1000, 'unixepoch'), '')", "label DESC")?;
        report.by_album = {
            let mut statement = db.prepare_cached(
                // CROSS JOIN fixes the order: from the few charged items to their
                // entries. The planner's own choice compared every album with
                // every item and every entry, and took minutes.
                "WITH sums AS MATERIALIZED (
                   SELECT collection_id, COUNT(*) AS items, SUM(quota) AS bytes FROM (
                     SELECT DISTINCT e.collection_id, m.media_key, m.quota FROM media m
                     CROSS JOIN media e INDEXED BY media_entries ON e.account_id = m.account_id AND e.dedup_key = m.dedup_key
                     WHERE m.account_id = ?1 AND m.canonical = 1 AND m.quota > 0 AND e.canonical = 0)
                   GROUP BY collection_id)
                 SELECT a.title, s.items, s.bytes FROM sums s JOIN albums a ON a.collection_id = s.collection_id
                 WHERE a.account_id = ?1 ORDER BY s.bytes DESC",
            )?;
            let rows = statement.query_map([account.as_str()], |row| {
                Ok(Breakdown { label: row.get(0)?, items: row.get::<_, i64>(1)? as u64, bytes: row.get::<_, i64>(2)? as u64 })
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // The text after the last dot; the whole name when there is none.
        report.by_format = group("lower(replace(file_name, rtrim(file_name, replace(file_name, '.', '')), ''))", "bytes DESC")?;
        Ok(report)
    }

    pub fn known_upload(&self, account: &AccountId, path: &Path) -> Result<Option<KnownUpload>> {
        let path = path.to_string_lossy();
        let row = self
            .lock()
            .query_row(
                "SELECT path, size, modified_at, sha1, media_key, unmetered FROM known_uploads WHERE account_id = ?1 AND path = ?2",
                params![account.as_str(), path],
                known_upload,
            )
            .optional()?;
        Ok(row)
    }

    /// Every file uploaded from this computer that the account remembers.
    pub fn known_upload_paths(&self, account: &AccountId) -> Result<Vec<PathBuf>> {
        let db = self.lock();
        let mut statement = db.prepare_cached("SELECT path FROM known_uploads WHERE account_id = ?1 ORDER BY path")?;
        let rows = statement.query_map([account.as_str()], |row| Ok(PathBuf::from(row.get::<_, String>(0)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remember_upload(&self, account: &AccountId, upload: &KnownUpload) -> Result<()> {
        self.lock().execute(
            "INSERT OR REPLACE INTO known_uploads (account_id, path, size, modified_at, sha1, media_key, unmetered, uploaded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                account.as_str(),
                upload.path,
                upload.size as i64,
                upload.modified_at_ms,
                upload.sha1_hex,
                upload.media_key,
                upload.unmetered,
                now_ms()
            ],
        )?;
        Ok(())
    }

    /// Uploads made without quota in mind whose cost was not read back yet.
    pub fn unchecked_unmetered(&self, account: &AccountId, limit: usize) -> Result<Vec<KnownUpload>> {
        let db = self.lock();
        let mut statement = db.prepare_cached(
            "SELECT path, size, modified_at, sha1, media_key, unmetered FROM known_uploads
             WHERE account_id = ?1 AND unmetered = 1 AND checked = 0 ORDER BY uploaded_at DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![account.as_str(), limit as i64], known_upload)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn record_upload_quota(&self, account: &AccountId, path: &str, quota: QuotaState) -> Result<()> {
        self.lock().execute(
            "UPDATE known_uploads SET quota = ?3, checked = ?3 IS NOT NULL WHERE account_id = ?1 AND path = ?2",
            params![account.as_str(), path, quota.to_stored()],
        )?;
        Ok(())
    }
}

fn known_upload(row: &Row<'_>) -> rusqlite::Result<KnownUpload> {
    Ok(KnownUpload {
        path: row.get(0)?,
        size: row.get::<_, i64>(1)? as u64,
        modified_at_ms: row.get(2)?,
        sha1_hex: row.get(3)?,
        media_key: row.get(4)?,
        unmetered: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, dedup: &str, quota: QuotaState) -> MediaItem {
        MediaItem {
            media_key: key.into(),
            dedup_key: dedup.into(),
            is_canonical: true,
            file_name: format!("{key}.JPG"),
            kind: MediaKind::Photo,
            origin: Origin::Own,
            size_bytes: 10,
            quota,
            taken_at_ms: 1_700_000_000_000,
            latitude: Some(-23.5),
            caption: Some("beach".into()),
            ..Default::default()
        }
    }

    fn db() -> (Db, AccountId, AccountId) {
        let db = Db::in_memory().unwrap();
        let a = db.add_profile("a@example.com").unwrap().id;
        let b = db.add_profile("b@example.com").unwrap().id;
        (db, a, b)
    }

    #[test]
    fn rows_round_trip_and_stay_in_their_account() {
        let (db, a, b) = db();
        let stored = item("k", "d", QuotaState::Unknown);
        db.apply_page(&a, std::slice::from_ref(&stored), &[], &[], &SyncState::default()).unwrap();
        assert_eq!(db.media_by_key(&a, "k").unwrap(), Some(stored));
        assert_eq!(db.media_by_key(&b, "k").unwrap(), None);
        db.apply_page(&b, &[], &[], &["k".into()], &SyncState::default()).unwrap();
        assert!(db.media_by_key(&a, "k").unwrap().is_some());
    }

    #[test]
    fn filters_and_report() {
        let (db, a, _) = db();
        let mut video = item("v", "2", QuotaState::Charged(50));
        video.kind = MediaKind::Video;
        video.file_name = "clip.MP4".into();
        let items = [item("p", "1", QuotaState::Charged(20)), video, item("f", "3", QuotaState::Free), item("u", "4", QuotaState::Unknown)];
        db.apply_page(&a, &items, &[], &[], &SyncState::default()).unwrap();
        let count = |filter| db.count_media(&a, &filter).unwrap().0;
        assert_eq!(count(MediaFilter::default()), 4);
        assert_eq!(count(MediaFilter { charged: true, ..Default::default() }), 2);
        assert_eq!(count(MediaFilter { free: true, ..Default::default() }), 1);
        assert_eq!(count(MediaFilter { quota_unknown: true, ..Default::default() }), 1);
        assert_eq!(count(MediaFilter { search: "beach".into(), kind: Some(MediaKind::Video), ..Default::default() }), 1);
        assert_eq!(count(MediaFilter { search: "%".into(), ..Default::default() }), 0);
        assert_eq!(count(MediaFilter { year: Some(2023), month: Some(11), ..Default::default() }), 4);
        assert_eq!(count(MediaFilter { year: Some(2022), ..Default::default() }), 0);
        let report = db.quota_report(&a).unwrap();
        assert_eq!((report.charged_bytes, report.free_items, report.unknown_items), (70, 1, 1));
        assert_eq!(report.by_format[0], Breakdown { label: "mp4".into(), items: 1, bytes: 50 });
        assert_eq!((report.photos, report.videos, report.charged_file_bytes, report.unknown_file_bytes), (3, 1, 20, 10));
        assert_eq!(report.by_month, [Breakdown { label: "2023-11".into(), items: 2, bytes: 70 }]);
        let entry = MediaItem { is_canonical: false, collection_id: "c".into(), ..item("e", "1", QuotaState::Unknown) };
        let album = Album { album_key: "A".into(), collection_id: "c".into(), title: "Trip".into(), ..Default::default() };
        db.apply_page(&a, &[entry], &[album], &[], &SyncState::default()).unwrap();
        assert_eq!(db.quota_report(&a).unwrap().by_album, [Breakdown { label: "Trip".into(), items: 1, bytes: 20 }]);
        assert_eq!(db.years(&a).unwrap(), [2023]);
    }

    #[test]
    fn a_folder_shows_everything_below_it_once_and_in_order() {
        let (db, a, _) = db();
        let entry = |key: &str, content: &str, album: &str, name: &str| MediaItem {
            is_canonical: false,
            collection_id: album.into(),
            file_name: name.into(),
            ..item(key, content, QuotaState::Unknown)
        };
        let items = [
            entry("a", "1", "css", "10 - Grid.mp4"),
            entry("b", "2", "css", "2 - Flex.mp4"),
            entry("c", "3", "html", "01 - Intro.mp4"),
            // The same lesson in both.
            entry("d", "3", "css", "01 - Intro.mp4"),
            entry("e", "4", "other", "3.mp4"),
        ];
        db.apply_page(&a, &items, &[], &[], &SyncState::default()).unwrap();
        let shown = |albums: &[&str], trashed| {
            let collections = albums.iter().map(|id| (*id).to_owned()).collect();
            let filter = MediaFilter { collections, trashed, sort: SortBy::Name, ..Default::default() };
            let names: Vec<_> = db.list_media(&a, &filter, 10, 0).unwrap().into_iter().map(|item| item.file_name).collect();
            assert_eq!(db.count_media(&a, &filter).unwrap().0, names.len() as u64);
            names
        };
        assert_eq!(shown(&["css", "html"], false), ["01 - Intro.mp4", "2 - Flex.mp4", "10 - Grid.mp4"]);
        assert_eq!(shown(&["html"], false), ["01 - Intro.mp4"]);
        assert!(shown(&["css", "html"], true).is_empty());
    }

    #[test]
    fn the_last_uploads_come_first() {
        let (db, a, _) = db();
        let sent = |key: &str, taken_at_ms, uploaded_at_ms| MediaItem { taken_at_ms, uploaded_at_ms, ..item(key, key, QuotaState::Free) };
        // The date of a photo says nothing about when it was sent, which may be unknown.
        let items = [sent("old-photo", 1, 30), sent("new-photo", 9, 20), sent("no-date", 5, 0)];
        db.apply_page(&a, &items, &[], &[], &SyncState::default()).unwrap();
        let keys = |sort| {
            let found = db.list_media(&a, &MediaFilter { sort, ..Default::default() }, 9, 0).unwrap();
            found.into_iter().map(|item| item.media_key).collect::<Vec<_>>()
        };
        assert_eq!(keys(SortBy::Uploaded), ["old-photo", "new-photo", "no-date"]);
        assert_eq!(keys(SortBy::Newest), ["new-photo", "no-date", "old-photo"]);
    }

    #[test]
    fn trashed_content_in_the_target_is_not_missing() {
        let (db, a, b) = db();
        db.apply_page(&a, &[item("1", "x", QuotaState::Free), item("2", "y", QuotaState::Free)], &[], &[], &SyncState::default()).unwrap();
        let trashed = MediaItem { trashed_at_ms: 1, ..item("9", "x", QuotaState::Free) };
        db.apply_page(&b, &[trashed], &[], &[], &SyncState::default()).unwrap();
        let missing = db.missing_in(&a, &b).unwrap();
        assert_eq!(missing.iter().map(|m| m.media_key.as_str()).collect::<Vec<_>>(), ["2"]);
    }

    #[test]
    fn reports_of_accounts_join() {
        let (db, a, b) = db();
        let page = |account, items: &[MediaItem]| db.apply_page(account, items, &[], &[], &SyncState::default()).unwrap();
        page(&a, &[item("p", "1", QuotaState::Charged(20)), item("q", "2", QuotaState::Unknown)]);
        page(&b, &[item("r", "3", QuotaState::Charged(5)), item("s", "4", QuotaState::Free)]);
        let mut total = db.quota_report(&a).unwrap();
        total.add(db.quota_report(&b).unwrap());
        assert_eq!((total.items, total.charged_bytes, total.free_items, total.unknown_items), (4, 25, 1, 1));
        assert_eq!(total.by_month, [Breakdown { label: "2023-11".into(), items: 2, bytes: 25 }]);
    }

    #[test]
    fn uploaded_paths_belong_to_their_account() {
        let (db, a, b) = db();
        let upload = KnownUpload {
            path: "C:/photos/1.jpg".into(),
            size: 1,
            modified_at_ms: 2,
            sha1_hex: "00".into(),
            media_key: "k".into(),
            unmetered: false,
        };
        db.remember_upload(&a, &upload).unwrap();
        assert_eq!(db.known_upload_paths(&a).unwrap(), [PathBuf::from("C:/photos/1.jpg")]);
        assert!(db.known_upload_paths(&b).unwrap().is_empty());
    }
}
