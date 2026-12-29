//! A window into one account's library. Only the rows near the visible ones
//! are in memory, so the number of items does not matter.

use crate::services;
use crate::session::{Changed, session};
use domain::{AccountId, MediaItem};
use gpui_kit::{AppContext as _, Context, Entity, Image, ImageFormat, Window};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use storage::MediaFilter;

const CHUNK: usize = 200;
const CHUNKS_KEPT: usize = 16;
const THUMBNAILS_KEPT: usize = 300;
const THUMBNAILS_AT_ONCE: usize = 12;
pub const THUMBNAIL_SIZE: u32 = 320;

struct Chunk {
    /// Which reading of the library it belongs to; older ones are replaced.
    reading: u64,
    items: Vec<MediaItem>,
}

pub enum Thumbnail {
    Loading,
    Ready(Arc<Image>),
    Unavailable,
}

pub struct Catalog {
    pub account: AccountId,
    pub filter: MediaFilter,
    pub total: usize,
    pub bytes: u64,
    /// Selected media keys, with the size of each item.
    pub selected: HashMap<String, u64>,
    /// How many times something else was shown; each starts at the top.
    pub turn: usize,
    chunks: HashMap<usize, Chunk>,
    asked: HashSet<(u64, usize)>,
    reading: u64,
    thumbnails: HashMap<String, Thumbnail>,
    thumbnail_order: VecDeque<String>,
    wanted: Vec<String>,
    /// Pictures on screen, which must fit in what is kept.
    shown: usize,
    loading: usize,
    /// The library changed since it was read.
    changed: bool,
}

impl Catalog {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut gpui_kit::App) -> Entity<Self> {
        cx.new(|cx| {
            let own = account.clone();
            cx.subscribe(&session(cx), move |this: &mut Self, session, change, cx| match change {
                Changed::Library(account) if *account == own => {
                    this.changed = true;
                    cx.notify();
                }
                // The pictures are the largest part of the memory, and are
                // fetched again when their library is back on screen.
                Changed::Accounts if session.read(cx).account.as_ref() != Some(&own) => this.forget_thumbnails(cx),
                _ => {}
            })
            .detach();
            let mut this = Self {
                account,
                filter: MediaFilter::default(),
                total: 0,
                bytes: 0,
                selected: HashMap::new(),
                turn: 0,
                chunks: HashMap::new(),
                asked: HashSet::new(),
                reading: 0,
                thumbnails: HashMap::new(),
                thumbnail_order: VecDeque::new(),
                wanted: Vec::new(),
                shown: 0,
                loading: 0,
                changed: false,
            };
            this.read_again(window, cx);
            this
        })
    }

    /// Shows something else. The selection does not survive: it could
    /// otherwise hold items that are no longer on screen.
    pub fn set_filter(&mut self, filter: MediaFilter, window: &mut Window, cx: &mut Context<Self>) {
        if filter != self.filter {
            self.filter = filter;
            self.turn += 1;
            self.chunks.clear();
            self.selected.clear();
            self.read_again(window, cx);
        }
    }

    /// Called when the library is drawn, so that one nobody sees costs nothing.
    pub fn catch_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.changed) {
            self.read_again(window, cx);
        }
    }

    fn forget_thumbnails(&mut self, cx: &mut Context<Self>) {
        self.wanted.clear();
        self.thumbnail_order.clear();
        for thumbnail in std::mem::take(&mut self.thumbnails).into_values() {
            if let Thumbnail::Ready(image) = thumbnail {
                image.remove_asset(cx);
            }
        }
    }

    fn read_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reading += 1;
        self.asked.clear();
        // What could not be fetched, such as without a connection, is tried again.
        self.thumbnails.retain(|_, thumbnail| !matches!(thumbnail, Thumbnail::Unavailable));
        self.thumbnail_order.retain(|key| self.thumbnails.contains_key(key));
        let (reading, account, filter) = (self.reading, self.account.clone(), self.filter.clone());
        services::read(
            window,
            cx,
            move |hub| Ok(hub.db().count_media(&account, &filter)?),
            move |this, (items, bytes), _, cx| {
                if this.reading == reading {
                    (this.total, this.bytes) = (items as usize, bytes);
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    pub fn item(&self, index: usize) -> Option<&MediaItem> {
        self.chunks.get(&(index / CHUNK))?.items.get(index % CHUNK)
    }

    /// Makes sure that the rows on screen, and a few around them, get read.
    pub fn show(&mut self, rows: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.total == 0 {
            return;
        }
        let last = (self.total - 1) / CHUNK;
        let (first_shown, last_shown) = (rows.start / CHUNK, rows.end.saturating_sub(1) / CHUNK);
        for chunk in first_shown.saturating_sub(1)..=(last_shown + 1).min(last) {
            let current = self.chunks.get(&chunk).is_some_and(|known| known.reading == self.reading);
            if !current && self.asked.insert((self.reading, chunk)) {
                self.read_chunk(chunk, window, cx);
            }
        }
        while self.chunks.len() > CHUNKS_KEPT {
            let Some(farthest) = self.chunks.keys().copied().max_by_key(|chunk| chunk.abs_diff(first_shown)) else { break };
            self.chunks.remove(&farthest);
            self.asked.remove(&(self.reading, farthest));
        }
    }

    fn read_chunk(&mut self, chunk: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (reading, account, filter) = (self.reading, self.account.clone(), self.filter.clone());
        services::read(
            window,
            cx,
            move |hub| Ok(hub.db().list_media(&account, &filter, CHUNK, chunk * CHUNK)?),
            move |this, items, _, cx| {
                if this.reading == reading {
                    this.chunks.insert(chunk, Chunk { reading, items });
                    cx.notify();
                }
            },
        );
    }

    pub fn thumbnail(&self, media_key: &str) -> Option<&Thumbnail> {
        self.thumbnails.get(media_key)
    }

    /// Replaces the list of pictures to fetch by the ones now on screen.
    pub fn want_thumbnails(&mut self, media_keys: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = media_keys.len();
        self.wanted = media_keys.into_iter().filter(|key| !self.thumbnails.contains_key(key)).rev().collect();
        self.fetch_thumbnails(window, cx);
    }

    fn fetch_thumbnails(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.loading < THUMBNAILS_AT_ONCE {
            let Some(key) = self.wanted.pop() else { break };
            if self.thumbnails.contains_key(&key) {
                continue;
            }
            self.loading += 1;
            self.thumbnails.insert(key.clone(), Thumbnail::Loading);
            let (account, asked) = (self.account.clone(), key.clone());
            services::run(
                window,
                cx,
                |hub| async move { hub.thumbnail(&account, &asked, THUMBNAIL_SIZE).await },
                |this, result, window, cx| {
                    this.loading -= 1;
                    let picture = result.ok().and_then(|bytes| Some(Image::from_bytes(format_of(&bytes)?, bytes.to_vec())));
                    this.keep_thumbnail(key, picture.map_or(Thumbnail::Unavailable, |image| Thumbnail::Ready(Arc::new(image))), cx);
                    this.fetch_thumbnails(window, cx);
                    cx.notify();
                },
            );
        }
    }

    fn keep_thumbnail(&mut self, key: String, thumbnail: Thumbnail, cx: &mut Context<Self>) {
        self.thumbnail_order.push_back(key.clone());
        self.thumbnails.insert(key, thumbnail);
        while self.thumbnail_order.len() > THUMBNAILS_KEPT.max(self.shown * 2) {
            let oldest = self.thumbnail_order.pop_front().and_then(|key| self.thumbnails.remove(&key));
            if let Some(Thumbnail::Ready(image)) = oldest {
                image.remove_asset(cx);
            }
        }
    }

    pub fn toggle(&mut self, media_key: &str, size: u64, cx: &mut Context<Self>) {
        if self.selected.remove(media_key).is_none() {
            self.selected.insert(media_key.to_owned(), size);
        }
        cx.notify();
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.selected.clear();
        cx.notify();
    }

    /// Leaves the selection of what was acted on, and nothing that was chosen
    /// meanwhile.
    pub fn deselect(&mut self, done: &[String], cx: &mut Context<Self>) {
        done.iter().for_each(|key| _ = self.selected.remove(key));
        cx.notify();
    }

    pub fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = (self.account.clone(), self.filter.clone());
        let (account, filter) = asked.clone();
        let read = move |hub: &application::Hub| {
            let items = hub.db().list_media(&account, &filter, i64::MAX as usize, 0)?;
            Ok(items.into_iter().map(|item| (item.media_key, item.size_bytes)).collect())
        };
        services::read(window, cx, read, move |this, selected, _, cx| {
            // The library may be read again meanwhile; the question is the same.
            if (&this.account, &this.filter) == (&asked.0, &asked.1) {
                this.selected = selected;
                cx.notify();
            }
        });
    }

    /// Reads the selected items as they are now and gives them to `act`.
    pub fn with_selection<V: 'static>(
        catalog: &Entity<Self>,
        window: &Window,
        cx: &mut Context<V>,
        act: impl FnOnce(&mut V, AccountId, Vec<MediaItem>, &mut Window, &mut Context<V>) + 'static,
    ) {
        let this = catalog.read(cx);
        let (account, keys) = (this.account.clone(), this.selected.keys().cloned().collect::<Vec<_>>());
        let owner = account.clone();
        let read = move |hub: &application::Hub| {
            let mut items = Vec::with_capacity(keys.len());
            for key in keys {
                items.extend(hub.db().media_by_key(&account, &key)?);
            }
            Ok(items)
        };
        services::read(window, cx, read, move |view, items, window, cx| act(view, owner, items, window, cx));
    }
}

pub fn format_of(bytes: &[u8]) -> Option<ImageFormat> {
    match media_engine::sniff(bytes) {
        media_engine::Format::Jpeg => Some(ImageFormat::Jpeg),
        media_engine::Format::Png => Some(ImageFormat::Png),
        media_engine::Format::WebP => Some(ImageFormat::Webp),
        media_engine::Format::Gif => Some(ImageFormat::Gif),
        _ => None,
    }
}
