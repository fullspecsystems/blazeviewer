//! Small pictures, sizes and dates in Browse (task #260): the `AppCore` half of [`crate::browse_tiles`].
//!
//! A host says which rows are in view and how large it draws them, and takes a tile when
//! [`browse_tiles_version`](AppCore::browse_tiles_version) has changed. Nothing is made for rows that nobody sees, while
//! somebody holds a key to go through photos, or while Browse is closed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;

use blaze_core::{InsertOutcome, ThumbTier};

use super::*;
use crate::browse::At;
use crate::browse_tiles::{Asking, Facts, InView, Pixels, Plan, Tile, EDGES};
use crate::decode_pool::Want;

/// A tile's key says whose picture it is: Browse's own, or one of the strip's.
const STRIPS: u64 = 1 << 63;

impl AppCore {
    /// These rows are in view, and a tile's longer side is drawn with so many pixels.
    pub fn browse_in_view(&mut self, first: At, last: At, pixels: u32) {
        let version = self.browse.version;
        if first.version != version || last.version != version {
            return; // the host will say it again for the rows there are now
        }
        let edge = EDGES.into_iter().find(|&e| pixels <= e);
        let edge = edge.unwrap_or(EDGES[EDGES.len() - 1]);
        self.browse.tiles.in_view = Some(InView {
            first: first.row.min(last.row),
            last: first.row.max(last.row),
            edge,
            rows: version,
        });
    }

    /// Another number whenever a tile, a size, a date or a folder's count has come or gone.
    pub fn browse_tiles_version(&self) -> u64 {
        let tiles = &self.browse.tiles;
        let strips = if self.browse_shares_the_strips() {
            self.thumbs.cache.dirty()
        } else {
            0
        };
        let folders = self.browse.counts.told + self.browse.sizes.told;
        (tiles.cache.dirty() + tiles.told + folders).wrapping_add(strips)
    }

    /// The small picture for a row, once there's one. `None` for a folder.
    pub fn browse_tile(&self, row: usize) -> Option<Tile<'_>> {
        let rows = self.browse_rows()?;
        let (listing, entry) = (rows.listing()?, *rows.entries.get(row)?);
        if !listing.has_picture(entry) {
            return None;
        }
        let number = self.browse.tiles.known(&listing.tile_id(entry));
        if let Some(own) = number.and_then(|n| self.browse.tiles.cache.get(n)) {
            return Some(Tile {
                key: own.gen,
                width: own.w,
                height: own.h,
                rgba: &own.payload.rgba,
            });
        }
        let strips = self.thumbs.cache.get(self.strips_item(listing, entry)?)?;
        // A film that can't be read has a dark box in the strip. In a list its icon says more (Ember, 2026-12-31).
        if strips.payload.is_placeholder() {
            return None;
        }
        Some(Tile {
            key: strips.gen | STRIPS,
            width: strips.w,
            height: strips.h,
            rgba: &strips.payload.rgba,
        })
    }

    /// The size and date of a row, once the drive has said so. A folder's size is that of everything in it ([`folder_size`](crate::folder_size)).
    pub fn browse_facts(&self, row: usize) -> Option<Facts> {
        let rows = self.browse_rows()?;
        let (listing, entry) = (rows.listing()?, *rows.entries.get(row)?);
        let asked = || {
            let tiles = &self.browse.tiles;
            let (_, facts) = tiles.facts.get(&tiles.known(&listing.tile_id(entry))?)?;
            Some(*facts)
        };
        let facts = listing.facts_of(entry).or_else(asked);
        let folder = listing.folder(entry);
        let size = folder.and_then(|f| self.folder_size(f));
        let more = folder.is_some_and(|f| f.size.is_none() && self.browse.sizes.is_more(f.at()));
        match size {
            None => facts,
            size => Some(Facts {
                size,
                more,
                ..facts.unwrap_or_default()
            }),
        }
    }

    /// Where the strip has this file, if it's easy to say: in the viewer's own deck, or at the same place in its folder.
    fn strips_item(&self, listing: &crate::browse_folder::Listing, entry: usize) -> Option<usize> {
        let item = listing.item(entry)?;
        let same = Arc::ptr_eq(&listing.files, &self.source)
            || listing
                .files
                .path(item)
                .is_some_and(|p| self.source.path(item) == Some(p));
        same.then_some(item)
    }

    /// Whether what's listed is in the viewer's deck, so that the strip's tiles are for these files, too.
    fn browse_shares_the_strips(&self) -> bool {
        !self.browse.strayed && self.thumbs.capture
    }

    /// Browse has been opened or closed: its tiles take their share of the memory from the strip's, or give it back.
    pub(super) fn share_tile_memory(&mut self) {
        let visible = self.browse.visible;
        self.browse.tiles.take_share(visible);
        let strips = self.browse.tiles.strips_share(visible);
        let demand = self.thumbs.demand(self.playlist.current().unwrap_or(0));
        self.thumbs.cache.set_budget(strips, &demand);
        if !visible {
            self.browse.tiles.asking = None;
            self.call_off_browse_tiles();
        }
    }

    fn call_off_browse_tiles(&mut self) {
        let tiles = &mut self.browse.tiles;
        tiles.planned = None;
        if !std::mem::take(&mut tiles.ordered) {
            return;
        }
        if let (Some((pool, _)), Some(listing)) = (
            &tiles.pool,
            self.browse.rows.as_ref().and_then(|r| r.listing()),
        ) {
            pool.set_targets(0, tiles.listing, &listing.files, &[]);
        }
    }

    /// Take in what's finished, and order what's missing. Whether there's something new to draw.
    pub(super) fn tick_browse_tiles(&mut self) -> bool {
        let mut new = self.poll_browse_facts();
        // Whoever goes through photos gets all of the machine.
        if self.held_nav().is_some() {
            self.call_off_browse_tiles();
            return new;
        }
        // What's finished is always taken in, also when nobody needs it any more. The threads count as busy until then.
        let landed = self.browse.tiles.landed();
        let rows = self.browse_rows().cloned();
        let listing = rows.as_ref().and_then(|r| r.listing());
        let (Some(view), Some(rows), Some(listing)) = (self.browse.tiles.in_view, &rows, listing)
        else {
            if !landed.is_empty() {
                self.browse.tiles.planned = None; // some of it may be wanted again
            }
            return new;
        };
        self.browse.tiles.work_on(&listing.files);
        let tiles = &mut self.browse.tiles;
        let plan = |tiles: &crate::browse_tiles::Tiles, rows: u64| Plan {
            rows,
            in_view: view,
            tiles: tiles.cache.dirty(),
            failed: tiles.failed.len(),
            told: tiles.told,
        };
        if landed.is_empty() && tiles.planned == Some(plan(tiles, self.browse.version)) {
            return new;
        }
        let seen = |p: &Plan| (p.rows, p.in_view) == (self.browse.version, view);
        if !tiles.planned.as_ref().is_some_and(seen) {
            tiles.no_room.clear();
        }
        let Some(demand) = tiles.demand(rows, view) else {
            return new;
        };
        for o in landed {
            // One for another listing is of no use: its number means another file here.
            let number = (o.key.content_gen == tiles.listing).then_some(o.key.item);
            let Some(&number) = number.and_then(|item| tiles.whose.get(&item)) else {
                continue;
            };
            // A piece that was begun in a look that's no longer chosen. Its tile is still stale, so it's ordered again.
            let old_look = o.look_gen < tiles.art_look
                && crate::scene_art::is_art_name(listing.files.name(o.key.item));
            if old_look {
                continue;
            }
            let edge = o.fit_tag.map_or(0, |f| f.max_width);
            let Some(tile) = o.into_image() else {
                tiles.failed.insert(number);
                new = true;
                continue;
            };
            let (w, h, bytes) = (tile.width, tile.height, tile.pixels.len() as u64);
            let tier = if tile.is_preview {
                ThumbTier::Preview
            } else {
                ThumbTier::Full
            };
            let pixels = Pixels {
                rgba: tile.pixels,
                edge,
            };
            let kept = tiles
                .cache
                .insert(number, tier, w, h, bytes, pixels, &demand);
            if kept == InsertOutcome::NoRoom {
                tiles.no_room.insert(number);
            }
            new = true;
        }
        // The facts first: a file that was changed gets another tile.
        self.ask_browse_facts(rows, &demand);
        self.order_browse_tiles(rows, view, &demand);
        let now = plan(&self.browse.tiles, self.browse.version);
        self.browse.tiles.planned = Some(now);
        new
    }

    fn order_browse_tiles(
        &mut self,
        rows: &crate::browse::Rows,
        view: InView,
        demand: &blaze_core::ThumbDemand,
    ) {
        let Some(listing) = rows.listing() else {
            return;
        };
        // A photo library's pictures come through its own fetcher, and the strip's are used.
        if listing.files.remote() {
            return;
        }
        // Which file is whose, for those that may be ordered now.
        let (from, to) = demand.overscan;
        let mut item_of = std::collections::HashMap::new();
        let mut have = std::collections::HashSet::new();
        for (cell, &entry) in rows.entries[from..=to].iter().enumerate() {
            let number = demand.cells.item_in(from + cell);
            if let (Some(number), Some(item)) = (number, listing.item(entry)) {
                item_of.insert(number, item);
                let strips = self
                    .strips_item(listing, entry)
                    .and_then(|i| self.thumbs.cache.get(i));
                if strips.is_some_and(|e| !e.stale) {
                    have.insert(number);
                }
            }
        }
        let tiles = &mut self.browse.tiles;
        // Drawn larger than before: the old picture stays until there's a better one.
        let small = |n: &usize| {
            tiles
                .cache
                .get(*n)
                .is_some_and(|e| e.payload.edge < view.edge)
        };
        let small: Vec<_> = item_of.keys().copied().filter(small).collect();
        small.into_iter().for_each(|n| tiles.cache.mark_stale(n));
        let skip =
            |n: usize| tiles.failed.contains(&n) || tiles.no_room.contains(&n) || have.contains(&n);
        let count = rows.entries.len();
        let plan = tiles
            .cache
            .fill_plan(demand, count, crate::thumbs::THUMB_MAX_FILL_JOBS, skip);
        if plan.is_empty() && !tiles.ordered {
            return;
        }
        tiles.whose = item_of
            .iter()
            .map(|(&number, &item)| (item, number))
            .collect();
        let fit = FitBox {
            max_width: view.edge,
            max_height: view.edge,
        };
        let mut films = 0;
        let now = |n: &&usize| {
            let film = crate::engine::poster_select_supported()
                && crate::browse_tiles::is_film(listing.files.as_ref(), item_of[*n]);
            films += usize::from(film);
            !film || films <= crate::browse_tiles::FILMS_AT_ONCE
        };
        let wants = plan.iter().filter(now);
        let wants: Vec<_> = wants.map(|n| Want::thumb(item_of[n], fit)).collect();
        #[cfg(test)]
        if tiles.first_order.is_empty() {
            let name = |n| listing.files.name(item_of[n]).to_string();
            tiles.first_order = plan.iter().map(name).collect();
        }
        let pool = &self.pool;
        let (pool, _) = tiles.pool.get_or_insert_with(|| {
            pool.for_tiles(
                crate::browse_tiles::workers(),
                crate::browse_tiles::IN_FLIGHT,
            )
        });
        pool.set_targets(0, tiles.listing, &listing.files, &wants);
        tiles.ordered = !wants.is_empty();
    }

    /// Ask for the sizes and dates of the rows in view that aren't known, or were asked for before the folder was read
    /// again. One drive, one question at a time, on one of the threads that may wait for it.
    fn ask_browse_facts(&mut self, rows: &crate::browse::Rows, demand: &blaze_core::ThumbDemand) {
        let Some(listing) = rows.listing() else {
            return;
        };
        let tiles = &mut self.browse.tiles;
        if tiles.asking.is_some() {
            return;
        }
        let (from, to) = demand.overscan;
        let mut about = Vec::new();
        for &entry in &rows.entries[from..=to] {
            let number = tiles.number(listing.tile_id(entry));
            let old = tiles.facts.get(&number);
            if old.is_some_and(|(when, _)| *when == tiles.listing) {
                continue;
            }
            match listing.facts_of(entry) {
                Some(facts) => tiles.learn(number, facts),
                None => match (listing.path(entry), listing.item(entry)) {
                    (Some(path), _) => about.push((number, path.to_path_buf())),
                    // An archive says how large what's in it is, and asks nobody for that.
                    (None, Some(item)) => {
                        let whole = listing.has_pages(); // a page isn't as large as its document
                        let size = listing.files.size_hint(item).filter(|_| !whole);
                        tiles.learn(
                            number,
                            Facts {
                                size,
                                ..Facts::default()
                            },
                        );
                        tiles.told += 1;
                    }
                    (None, None) => {}
                },
            }
        }
        let Some((_, first)) = about.first() else {
            return;
        };
        let drive = crate::readers::Place::to_list(first);
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let stop = off.clone();
        let (numbers, paths): (Vec<_>, Vec<_>) = about.into_iter().unzip();
        tiles.asking = Some(Asking {
            about: numbers,
            listing: tiles.listing,
            off: off.clone(),
            answer,
            asked: self.now,
        });
        self.tree_readers.run(drive, off, move || {
            let still = paths.iter().take_while(|_| !stop.load(Ordering::Relaxed));
            let _ = tell.send(still.map(|p| Facts::of(p)).collect());
        });
    }

    fn poll_browse_facts(&mut self) -> bool {
        let tiles = &mut self.browse.tiles;
        let Some(asking) = &tiles.asking else {
            return false;
        };
        let facts = match asking.answer.try_recv() {
            Ok(facts) => facts,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Vec::new(),
        };
        let listing = asking.listing;
        let about = std::mem::take(&mut tiles.asking.as_mut().expect("just looked").about);
        tiles.asking = None;
        let nothing = vec![Facts::default(); about.len().saturating_sub(facts.len())];
        for (number, facts) in about.into_iter().zip(facts.into_iter().chain(nothing)) {
            if listing == tiles.listing {
                tiles.learn(number, facts);
            }
        }
        tiles.told += 1;
        true
    }
}

#[cfg(test)]
#[path = "browse_tiles_tests.rs"]
pub(super) mod tests;
