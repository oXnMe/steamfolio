//! Bounded LRU GPU ImageCache for GPUI `uniform_list` cover art.
//!
//! GPUI's default `RetainAllImageCache` stores decoded textures in an unbounded `FxHashMap`
//! and never evicts them, which can balloon VRAM to multiple gigabytes when scrolling a 10,000-game
//! Steam library. `LruImageCache` caps residency at `capacity` entries (~60 MB max VRAM) and calls
//! `cx.drop_image(...)` whenever an entry is evicted.

use gpui_kit::{
    hash, App, AppContext as _, Entity, ImageCache, ImageCacheError, ImageCacheItem, RenderImage,
    Resource, Window,
};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

struct CacheEntry {
    item: ImageCacheItem,
    epoch: u64,
}

/// Bounded LRU image cache implementing `gpui::ImageCache`.
pub struct LruImageCache {
    capacity: usize,
    epoch: u64,
    entries: HashMap<u64, CacheEntry>,
    lru: VecDeque<(u64, u64)>,
    evicted_count: usize,
}

impl LruImageCache {
    pub fn new(capacity: usize, cx: &mut App) -> Entity<Self> {
        let cap = capacity.max(16);
        let entity = cx.new(|_| Self {
            capacity: cap,
            epoch: 0,
            entries: HashMap::with_capacity(cap + 16),
            lru: VecDeque::with_capacity(cap * 2),
            evicted_count: 0,
        });
        cx.observe_release(&entity, |cache, cx| {
            for (_, entry) in cache.entries.drain() {
                if let Some(Ok(img)) = entry.item.get() {
                    cx.drop_image(img, None);
                }
            }
            cache.lru.clear();
        })
        .detach();
        entity
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn evicted_count(&self) -> usize {
        self.evicted_count
    }

    fn compact_lru(&mut self) {
        let entries = &self.entries;
        self.lru
            .retain(|&(k, ep)| entries.get(&k).map(|e| e.epoch == ep).unwrap_or(false));
    }

    fn evict_if_needed(&mut self, window: &mut Window, cx: &mut App) {
        while self.entries.len() > self.capacity {
            let Some((k, ep)) = self.lru.pop_front() else {
                break;
            };
            let is_stale = self
                .entries
                .get(&k)
                .map(|e| e.epoch != ep)
                .unwrap_or(true);
            if is_stale {
                continue;
            }
            if let Some(removed) = self.entries.remove(&k) {
                self.evicted_count += 1;
                if let Some(Ok(img)) = removed.item.get() {
                    cx.drop_image(img, Some(window));
                }
            }
        }
    }
}

impl ImageCache for LruImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = hash(resource);
        self.epoch = self.epoch.wrapping_add(1);
        let ep = self.epoch;

        let res = if let Some(entry) = self.entries.get_mut(&key) {
            entry.epoch = ep;
            entry.item.use_image(window)
        } else {
            let item = ImageCacheItem::new(resource, cx);
            let res = item.use_image(window);
            self.entries.insert(key, CacheEntry { item, epoch: ep });
            res
        };

        self.lru.push_back((key, ep));
        if self.lru.len() > self.capacity * 4 {
            self.compact_lru();
        }
        self.evict_if_needed(window, cx);
        res
    }
}

/// Pure testable LRU bookkeeping core (no GPUI `Window` required) so unit tests can assert
/// exact capacity & eviction counts on every CI platform.
#[derive(Debug)]
pub struct LruBookkeeper {
    capacity: usize,
    epoch: u64,
    entries: HashMap<u64, u64>,
    lru: VecDeque<(u64, u64)>,
    pub evicted: usize,
}

impl LruBookkeeper {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            epoch: 0,
            entries: HashMap::with_capacity(cap + 8),
            lru: VecDeque::with_capacity(cap * 2),
            evicted: 0,
        }
    }

    pub fn access(&mut self, key: u64) -> Option<u64> {
        self.epoch = self.epoch.wrapping_add(1);
        let ep = self.epoch;
        self.entries.insert(key, ep);
        self.lru.push_back((key, ep));
        if self.lru.len() > self.capacity * 4 {
            let entries = &self.entries;
            self.lru
                .retain(|&(k, e)| entries.get(&k).copied() == Some(e));
        }
        while self.entries.len() > self.capacity {
            let (old_k, old_ep) = self.lru.pop_front()?;
            if self.entries.get(&old_k).copied() == Some(old_ep) {
                self.entries.remove(&old_k);
                self.evicted += 1;
                return Some(old_k);
            }
        }
        None
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, key: u64) -> bool {
        self.entries.contains_key(&key)
    }
}
