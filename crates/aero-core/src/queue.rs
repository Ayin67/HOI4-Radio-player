//! Playback queue state machine — pure, deterministic (RNG injected), no I/O.
//!
//! Design notes
//! ------------
//! * Every queue entry has a stable `uid` (`u64`); the `current` pointer is stored
//!   as a uid so reordering never loses the playing item.
//! * `entries` order is the *display order* (what drag & drop manipulates).
//! * Shuffle mode additionally keeps a permutation `shuffle_order` of entry uids
//!   plus a cursor, so "next" follows a fair shuffle without repeats in a cycle.
//! * Structural edits push an undo snapshot; undo restores items + current track.
//!   The undo stack lives in memory only (bounded); the persisted snapshot does
//!   not include it.
//! * All randomness comes from the caller (`&mut impl Rng`), which makes
//!   shuffle behaviour and distribution testable and reproducible.

use crate::ids::{QueueUid, TrackId};
use crate::models::Track;
use rand::seq::SliceRandom;
use rand::Rng;
use serde::{Deserialize, Serialize};

/// Playback order mode.
///
/// * `Sequential`  — play 0..n then stop at the last track.
/// * `RepeatAll`   — play 0..n in a loop.
/// * `RepeatOne`   — automatic track end repeats the same track; manual
///                   `next`/`prev` still moves to the neighbouring track.
/// * `Shuffle`     — play in a shuffled permutation; each cycle contains every
///                   track exactly once; a new cycle avoids starting with the
///                   track(s) that just finished, so the boundary never repeats
///                   immediately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PlayMode {
    #[default]
    Sequential,
    RepeatAll,
    RepeatOne,
    Shuffle,
}

impl PlayMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PlayMode::Sequential => "sequential",
            PlayMode::RepeatAll => "repeatAll",
            PlayMode::RepeatOne => "repeatOne",
            PlayMode::Shuffle => "shuffle",
        }
    }
    pub fn parse(value: &str) -> Option<PlayMode> {
        match value {
            "sequential" => Some(PlayMode::Sequential),
            "repeatAll" => Some(PlayMode::RepeatAll),
            "repeatOne" => Some(PlayMode::RepeatOne),
            "shuffle" => Some(PlayMode::Shuffle),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
    pub uid: QueueUid,
    pub track_id: TrackId,
}

/// Persisted form of the queue (also used as the restore payload).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct QueueSnapshot {
    pub entries: Vec<QueueEntry>,
    pub current_uid: Option<QueueUid>,
    pub mode: PlayMode,
    pub shuffle_order: Vec<QueueUid>,
    pub shuffle_cursor: usize,
}

/// In-memory undo record: restores queue contents and the current item.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UndoSnapshot {
    entries: Vec<QueueEntry>,
    current_uid: Option<QueueUid>,
}

/// Queue operation errors (mapped to protocol errors by the service layer).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    #[error("index {index} out of range (queue length {len})")]
    IndexOutOfRange { index: usize, len: usize },
    #[error("nothing to undo")]
    NothingToUndo,
}

/// What should happen when the current track reaches its natural end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdvanceOutcome {
    /// Reload and replay the current track from the beginning (`repeatOne`).
    Repeat,
    /// Move to the given track and start playing it.
    Play(TrackId),
    /// No further track: stop playback at the end of the queue.
    Stop,
}

/// Result of an explicit `next` / `previous` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrevOutcome {
    /// Restart the current track from 0 ms (position was past the restart threshold).
    Restart,
    /// Move to the given track and start playing it.
    Play(TrackId),
}

/// A queue item resolved with its current library row for protocol consumers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItemView {
    pub uid: QueueUid,
    pub track_id: TrackId,
    /// `None` if the id is no longer present in the library (should not happen;
    /// tracks are tombstoned rather than deleted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Track>,
}

/// Authoritative queue as exposed through `app.getState` and `queue.get`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    pub items: Vec<QueueItemView>,
    pub current_index: Option<usize>,
    pub current_uid: Option<QueueUid>,
    pub mode: PlayMode,
    pub can_undo: bool,
    pub undo_depth: u32,
    pub revision: u64,
}

/// Maximum number of undo steps kept in memory.
pub const MAX_UNDO_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queue {
    entries: Vec<QueueEntry>,
    current_uid: Option<QueueUid>,
    mode: PlayMode,
    shuffle_order: Vec<QueueUid>,
    shuffle_cursor: usize,
    next_uid: QueueUid,
    undo_stack: Vec<UndoSnapshot>,
    revision: u64,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            current_uid: None,
            mode: PlayMode::Sequential,
            shuffle_order: Vec::new(),
            shuffle_cursor: 0,
            next_uid: 1,
            undo_stack: Vec::new(),
            revision: 0,
        }
    }

    /// Restore from a persisted snapshot. Defensive: drops dangling uids and
    /// repairs an inconsistent shuffle order instead of trusting stored data.
    pub fn from_snapshot(snapshot: QueueSnapshot) -> Self {
        let mut q = Queue::new();
        q.entries = snapshot.entries;
        q.next_uid = q.entries.iter().map(|e| e.uid).max().unwrap_or(0) + 1;
        q.mode = snapshot.mode;
        q.current_uid = snapshot
            .current_uid
            .filter(|uid| q.entries.iter().any(|e| e.uid == *uid));
        if q.current_uid.is_none() && !q.entries.is_empty() {
            q.current_uid = Some(q.entries[0].uid);
        }
        if q.mode == PlayMode::Shuffle {
            let valid: Vec<QueueUid> = snapshot
                .shuffle_order
                .into_iter()
                .filter(|uid| q.entries.iter().any(|e| e.uid == *uid))
                .collect();
            let mut order: Vec<QueueUid> = Vec::with_capacity(q.entries.len());
            for uid in valid {
                if !order.contains(&uid) {
                    order.push(uid);
                }
            }
            for e in &q.entries {
                if !order.contains(&e.uid) {
                    order.push(e.uid);
                }
            }
            q.shuffle_order = order;
            q.shuffle_cursor = snapshot
                .shuffle_cursor
                .min(q.shuffle_order.len().saturating_sub(1));
            if let Some(cur) = q.current_uid {
                if let Some(pos) = q.shuffle_order.iter().position(|u| *u == cur) {
                    q.shuffle_cursor = pos;
                }
            } else {
                q.shuffle_cursor = 0;
            }
        }
        q
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            entries: self.entries.clone(),
            current_uid: self.current_uid,
            mode: self.mode,
            shuffle_order: self.shuffle_order.clone(),
            shuffle_cursor: self.shuffle_cursor,
        }
    }

    // ------------------------------------------------------------------ views

    pub fn entries(&self) -> &[QueueEntry] {
        &self.entries
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn mode(&self) -> PlayMode {
        self.mode
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }
    pub fn current_uid(&self) -> Option<QueueUid> {
        self.current_uid
    }
    pub fn current_index(&self) -> Option<usize> {
        let cur = self.current_uid?;
        self.entries.iter().position(|e| e.uid == cur)
    }
    pub fn current_track(&self) -> Option<&TrackId> {
        let idx = self.current_index()?;
        Some(&self.entries[idx].track_id)
    }
    pub fn track_at(&self, index: usize) -> Option<&TrackId> {
        self.entries.get(index).map(|e| &e.track_id)
    }
    /// The permutation used in shuffle mode (empty otherwise). Exposed for tests
    /// and diagnostics; not part of the persisted protocol state.
    pub fn shuffle_order(&self) -> &[QueueUid] {
        &self.shuffle_order
    }
    pub fn shuffle_cursor(&self) -> usize {
        self.shuffle_cursor
    }

    // ------------------------------------------------------------- internals

    fn push_undo(&mut self) {
        self.undo_stack.push(UndoSnapshot {
            entries: self.entries.clone(),
            current_uid: self.current_uid,
        });
        if self.undo_stack.len() > MAX_UNDO_DEPTH {
            let overflow = self.undo_stack.len() - MAX_UNDO_DEPTH;
            self.undo_stack.drain(0..overflow);
        }
    }

    fn next_entry(&mut self, track_id: TrackId) -> QueueEntry {
        let uid = self.next_uid;
        self.next_uid += 1;
        QueueEntry { uid, track_id }
    }

    /// All entry uids in display order.
    fn all_uids(&self) -> Vec<QueueUid> {
        self.entries.iter().map(|e| e.uid).collect()
    }

    /// Build a fresh shuffle permutation with the current item (if any) first.
    fn rebuild_shuffle_with_current(&mut self, rng: &mut impl Rng) {
        let uids = self.all_uids();
        let first = self.current_uid.filter(|u| uids.contains(u));
        let mut order: Vec<QueueUid> = Vec::with_capacity(uids.len());
        let mut rest: Vec<QueueUid> = uids.into_iter().filter(|u| Some(*u) != first).collect();
        rest.shuffle(rng);
        if let Some(f) = first {
            order.push(f);
        }
        order.extend(rest);
        self.shuffle_order = order;
        self.shuffle_cursor = 0;
    }

    fn is_forbidden_start(order: &[QueueUid], forbidden: &[QueueUid]) -> bool {
        order.first().map(|u| forbidden.contains(u)).unwrap_or(false)
    }

    /// Build a new shuffle cycle that does not start with recently played tracks.
    fn reshuffle_cycle(
        uids: &[QueueUid],
        last_played: Option<QueueUid>,
        second_last_played: Option<QueueUid>,
        rng: &mut impl Rng,
    ) -> Vec<QueueUid> {
        let mut order = uids.to_vec();
        order.shuffle(rng);
        let n = order.len();
        if n <= 1 {
            return order;
        }
        // Avoid the track that just ended; for n > 2 also avoid the one before it
        // so the listener never hears a short A,B,A,B loop across a cycle boundary.
        let mut forbidden: Vec<QueueUid> = Vec::new();
        if let Some(last) = last_played {
            if uids.contains(&last) {
                forbidden.push(last);
            }
        }
        if n > 2 {
            if let Some(prev) = second_last_played {
                if uids.contains(&prev) && !forbidden.contains(&prev) {
                    forbidden.push(prev);
                }
            }
        }
        if forbidden.is_empty() {
            return order;
        }
        // Rejection sampling with a bounded number of retries…
        for _ in 0..24 {
            if !Self::is_forbidden_start(&order, &forbidden) {
                return order;
            }
            let j = rng.gen_range(1..n);
            order.swap(0, j);
        }
        // …then a deterministic repair (always terminates, keeps uniformity bias tiny).
        if Self::is_forbidden_start(&order, &forbidden) {
            if let Some(pos) = order.iter().position(|u| !forbidden.contains(u)) {
                order.rotate_left(pos);
            }
        }
        order
    }

    // ------------------------------------------------------------ mutations

    /// Replace the whole queue (used by "play these tracks" / `queue.set`).
    ///
    /// `start_index` picks the current item; `None` or an out-of-range value
    /// selects the first track. An empty list clears the queue.
    pub fn replace(
        &mut self,
        track_ids: Vec<TrackId>,
        start_index: Option<usize>,
        rng: &mut impl Rng,
    ) -> Vec<QueueEntry> {
        self.push_undo();
        let mut entries = Vec::with_capacity(track_ids.len());
        for tid in track_ids {
            entries.push(self.next_entry(tid));
        }
        self.entries = entries;
        self.current_uid = if self.entries.is_empty() {
            None
        } else {
            let idx = start_index.unwrap_or(0).min(self.entries.len() - 1);
            Some(self.entries[idx].uid)
        };
        if self.mode == PlayMode::Shuffle {
            self.rebuild_shuffle_with_current(rng);
        } else {
            self.shuffle_order.clear();
            self.shuffle_cursor = 0;
        }
        self.revision += 1;
        self.entries.clone()
    }

    /// Append tracks to the end of the queue ("稍后播放" / add to queue).
    ///
    /// If the queue had no current item, the first appended track becomes current
    /// (so a subsequent `playback.play` has something to play). Existing playback
    /// state is otherwise untouched: appending never interrupts the current track.
    pub fn append(&mut self, track_ids: &[TrackId], rng: &mut impl Rng) -> Vec<QueueEntry> {
        if track_ids.is_empty() {
            return Vec::new();
        }
        let _ = rng;
        self.push_undo();
        let was_empty = self.entries.is_empty();
        let mut added = Vec::with_capacity(track_ids.len());
        for tid in track_ids {
            let entry = self.next_entry(tid.clone());
            if self.mode == PlayMode::Shuffle {
                self.shuffle_order.push(entry.uid);
            }
            self.entries.push(entry.clone());
            added.push(entry);
        }
        if self.current_uid.is_none() {
            let uid = added[0].uid;
            self.current_uid = Some(uid);
            if self.mode == PlayMode::Shuffle {
                if let Some(pos) = self.shuffle_order.iter().position(|u| *u == uid) {
                    self.shuffle_order.remove(pos);
                    self.shuffle_order.insert(0, uid);
                    self.shuffle_cursor = 0;
                }
            }
        }
        let _ = was_empty;
        self.revision += 1;
        added
    }

    /// Insert tracks immediately after the current item ("插播下一首" / play next).
    ///
    /// In shuffle mode the inserted tracks also land directly after the shuffle
    /// cursor, so pressing next plays them in the given order. Inserting never
    /// interrupts the currently playing track. If there is no current item the
    /// tracks are inserted at the front and the first one becomes current.
    pub fn insert_next(&mut self, track_ids: &[TrackId], rng: &mut impl Rng) -> Vec<QueueEntry> {
        if track_ids.is_empty() {
            return Vec::new();
        }
        self.push_undo();
        let mut new_entries = Vec::with_capacity(track_ids.len());
        for tid in track_ids {
            new_entries.push(self.next_entry(tid.clone()));
        }
        let current_idx = self.current_index();
        let insertion_index = match current_idx {
            Some(i) => i + 1,
            None => 0,
        };
        let had_current = self.current_uid.is_some();
        self.entries.splice(insertion_index..insertion_index, new_entries.clone());
        if self.mode == PlayMode::Shuffle {
            if had_current {
                let pos = (self.shuffle_cursor + 1).min(self.shuffle_order.len());
                let uids: Vec<QueueUid> = new_entries.iter().map(|e| e.uid).collect();
                self.shuffle_order.splice(pos..pos, uids);
            } else {
                self.rebuild_shuffle_with_current(rng);
            }
        }
        if !had_current {
            self.current_uid = Some(new_entries[0].uid);
            if self.mode == PlayMode::Shuffle {
                self.rebuild_shuffle_with_current(rng);
            }
        }
        self.revision += 1;
        new_entries
    }

    /// Remove the entry at `index` (display order). Returns the removed track id.
    ///
    /// If the current item is removed, the current pointer moves to what would
    /// play next: the following entry in display order (`sequential`-like modes)
    /// or the next entry of the shuffle cycle; if none remain, current becomes
    /// `None` and the queue is empty. Callers decide whether playback continues.
    pub fn remove(&mut self, index: usize) -> Result<TrackId, QueueError> {
        let len = self.entries.len();
        if index >= len {
            return Err(QueueError::IndexOutOfRange { index, len });
        }
        self.push_undo();
        let removed = self.entries.remove(index);
        let was_current = self.current_uid == Some(removed.uid);
        if self.mode == PlayMode::Shuffle {
            if let Some(pos) = self.shuffle_order.iter().position(|u| *u == removed.uid) {
                self.shuffle_order.remove(pos);
                if pos < self.shuffle_cursor {
                    self.shuffle_cursor -= 1;
                }
            }
            if self.entries.is_empty() {
                self.current_uid = None;
                self.shuffle_cursor = 0;
            } else if was_current {
                if self.shuffle_cursor >= self.shuffle_order.len() {
                    self.shuffle_cursor = 0;
                }
                self.current_uid = self.shuffle_order.get(self.shuffle_cursor).copied();
            }
        } else if was_current {
            if self.entries.is_empty() {
                self.current_uid = None;
            } else {
                let next_idx = index.min(self.entries.len() - 1);
                self.current_uid = Some(self.entries[next_idx].uid);
            }
        }
        self.revision += 1;
        Ok(removed.track_id)
    }

    /// Move the entry at `from` so that it ends up at index `to` (both are
    /// indices in the current display list; `to` is the final position).
    pub fn move_item(&mut self, from: usize, to: usize) -> Result<(), QueueError> {
        let len = self.entries.len();
        if from >= len {
            return Err(QueueError::IndexOutOfRange { index: from, len });
        }
        if to >= len {
            return Err(QueueError::IndexOutOfRange { index: to, len });
        }
        if from == to {
            return Ok(());
        }
        self.push_undo();
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
        // Shuffle play order is independent of display order; current follows uid.
        self.revision += 1;
        Ok(())
    }

    /// Empty the queue and clear the current pointer. Playback should be stopped
    /// by the caller. Undo restores the previous content and current item.
    pub fn clear(&mut self) {
        if self.entries.is_empty() && self.current_uid.is_none() {
            return;
        }
        self.push_undo();
        self.entries.clear();
        self.current_uid = None;
        self.shuffle_order.clear();
        self.shuffle_cursor = 0;
        self.revision += 1;
    }

    /// Restore the queue content and current item from the last undo snapshot.
    /// Does not change the active play mode; the shuffle cycle is rebuilt so the
    /// restored current item starts the cycle.
    pub fn undo(&mut self, rng: &mut impl Rng) -> Result<(), QueueError> {
        let snap = self.undo_stack.pop().ok_or(QueueError::NothingToUndo)?;
        self.entries = snap.entries;
        self.current_uid = snap
            .current_uid
            .filter(|uid| self.entries.iter().any(|e| e.uid == *uid));
        if self.current_uid.is_none() && !self.entries.is_empty() {
            self.current_uid = Some(self.entries[0].uid);
        }
        if self.mode == PlayMode::Shuffle {
            self.rebuild_shuffle_with_current(rng);
        } else {
            self.shuffle_order.clear();
            self.shuffle_cursor = 0;
        }
        self.revision += 1;
        Ok(())
    }

    /// Select the item at `index` as current (if shuffle, cursor follows it).
    pub fn jump(&mut self, index: usize) -> Result<TrackId, QueueError> {
        let len = self.entries.len();
        if index >= len {
            return Err(QueueError::IndexOutOfRange { index, len });
        }
        let uid = self.entries[index].uid;
        self.current_uid = Some(uid);
        if self.mode == PlayMode::Shuffle {
            if let Some(pos) = self.shuffle_order.iter().position(|u| *u == uid) {
                self.shuffle_cursor = pos;
            }
        }
        self.revision += 1;
        Ok(self.entries[index].track_id.clone())
    }

    /// Change the play mode. Switching to shuffle builds a fresh permutation
    /// beginning with the current item; switching away discards the permutation.
    pub fn set_mode(&mut self, mode: PlayMode, rng: &mut impl Rng) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == PlayMode::Shuffle {
            self.rebuild_shuffle_with_current(rng);
        } else {
            self.shuffle_order.clear();
            self.shuffle_cursor = 0;
        }
        self.revision += 1;
    }

    // --------------------------------------------------------- navigation

    fn take_current(&mut self) -> Option<TrackId> {
        self.current_index().map(|i| self.entries[i].track_id.clone())
    }

    /// Natural end-of-track transition.
    pub fn advance_on_end(&mut self, rng: &mut impl Rng) -> AdvanceOutcome {
        if self.entries.is_empty() {
            self.current_uid = None;
            return AdvanceOutcome::Stop;
        }
        if self.current_uid.is_none() {
            let idx = if self.mode == PlayMode::Shuffle { 0 } else { 0 };
            let uid = if self.mode == PlayMode::Shuffle {
                self.shuffle_order.first().copied().unwrap_or(self.entries[idx].uid)
            } else {
                self.entries[idx].uid
            };
            self.current_uid = Some(uid);
            self.revision += 1;
            return AdvanceOutcome::Play(self.take_current().unwrap());
        }
        if self.mode == PlayMode::RepeatOne {
            return AdvanceOutcome::Repeat;
        }
        match self.step_forward(rng, self.mode == PlayMode::RepeatAll) {
            Some(track) => AdvanceOutcome::Play(track),
            None => AdvanceOutcome::Stop,
        }
    }

    /// Explicit `next` command. RepeatOne behaves like RepeatAll here (manual
    /// next moves to the next track). Sequential on the last track returns Stop.
    pub fn advance_manual(&mut self, rng: &mut impl Rng) -> AdvanceOutcome {
        if self.entries.is_empty() {
            return AdvanceOutcome::Stop;
        }
        if self.current_uid.is_none() {
            return self.advance_on_end(rng);
        }
        match self.step_forward(rng, self.mode != PlayMode::Sequential) {
            Some(track) => AdvanceOutcome::Play(track),
            None => AdvanceOutcome::Stop,
        }
    }

    /// Advance to the next track. `wrap` controls whether Sequential wraps.
    fn step_forward(&mut self, rng: &mut impl Rng, wrap: bool) -> Option<TrackId> {
        if self.mode == PlayMode::Shuffle {
            let last_played = self.current_uid;
            if self.shuffle_cursor + 1 < self.shuffle_order.len() {
                self.shuffle_cursor += 1;
                let uid = self.shuffle_order[self.shuffle_cursor];
                self.current_uid = Some(uid);
                self.revision += 1;
                return self.take_current();
            }
            // End of a shuffle cycle: build a new permutation avoiding a repeat at the boundary.
            let uids = self.all_uids();
            // In shuffle play order the track that preceded `last_played` is the
            // entry just before the cursor in the current permutation.
            let second_last = if self.shuffle_cursor > 0 {
                self.shuffle_order.get(self.shuffle_cursor - 1).copied()
            } else {
                None
            };
            let order = Self::reshuffle_cycle(&uids, last_played, second_last, rng);
            self.shuffle_order = order;
            self.shuffle_cursor = 0;
            let uid = self.shuffle_order[0];
            self.current_uid = Some(uid);
            self.revision += 1;
            return self.take_current();
        }
        let idx = self.current_index()?;
        if idx + 1 < self.entries.len() {
            self.current_uid = Some(self.entries[idx + 1].uid);
            self.revision += 1;
            Some(self.entries[idx + 1].track_id.clone())
        } else if wrap {
            self.current_uid = Some(self.entries[0].uid);
            self.revision += 1;
            Some(self.entries[0].track_id.clone())
        } else {
            None
        }
    }

    /// Explicit `previous` command. When `position_ms` is beyond
    /// `restart_threshold_ms` (and `allow_restart` is true) the current track is
    /// restarted instead of moving back.
    pub fn previous(
        &mut self,
        position_ms: u64,
        restart_threshold_ms: u64,
        allow_restart: bool,
        rng: &mut impl Rng,
    ) -> PrevOutcome {
        if self.entries.is_empty() || self.current_uid.is_none() {
            return PrevOutcome::Restart;
        }
        if allow_restart && position_ms > restart_threshold_ms {
            return PrevOutcome::Restart;
        }
        let _ = rng;
        if self.mode == PlayMode::Shuffle {
            if self.shuffle_cursor > 0 {
                self.shuffle_cursor -= 1;
                let uid = self.shuffle_order[self.shuffle_cursor];
                self.current_uid = Some(uid);
                self.revision += 1;
                return PrevOutcome::Play(self.take_current().unwrap());
            }
            return PrevOutcome::Restart;
        }
        let idx = self.current_index().unwrap_or(0);
        if idx > 0 {
            self.current_uid = Some(self.entries[idx - 1].uid);
            self.revision += 1;
            PrevOutcome::Play(self.take_current().unwrap())
        } else if matches!(self.mode, PlayMode::RepeatAll | PlayMode::RepeatOne) {
            let uid = self.entries[self.entries.len() - 1].uid;
            self.current_uid = Some(uid);
            self.revision += 1;
            PrevOutcome::Play(self.take_current().unwrap())
        } else {
            PrevOutcome::Restart
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::StdRng;
    use rand::SeedableRng;
    use std::collections::{HashMap, HashSet};

    fn rng(seed: u64) -> StdRng {
        StdRng::seed_from_u64(seed)
    }

    fn tids(n: usize) -> Vec<TrackId> {
        (0..n).map(|i| TrackId::from_raw(format!("trk_{i}"))).collect()
    }

    fn ids(q: &Queue) -> Vec<String> {
        q.entries().iter().map(|e| e.track_id.0.clone()).collect()
    }

    #[test]
    fn replace_sets_current_and_undo_restores() {
        let mut q = Queue::new();
        let mut r = rng(1);
        q.replace(tids(3), Some(1), &mut r);
        assert_eq!(q.len(), 3);
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current_track().unwrap().0, "trk_1");
        assert!(q.can_undo());
        q.undo(&mut r).unwrap();
        assert_eq!(q.len(), 0);
        assert_eq!(q.current_index(), None);
        assert!(!q.can_undo());
        assert!(matches!(q.undo(&mut r), Err(QueueError::NothingToUndo)));
    }

    #[test]
    fn append_does_not_interrupt_current_and_selects_first_when_empty() {
        let mut q = Queue::new();
        let mut r = rng(2);
        let added = q.append(&tids(2), &mut r);
        assert_eq!(added.len(), 2);
        assert_eq!(q.current_index(), Some(0));
        q.replace(vec![TrackId::from_raw("trk_10")], Some(0), &mut r);
        q.append(&[TrackId::from_raw("trk_11"), TrackId::from_raw("trk_12")], &mut r);
        assert_eq!(ids(&q), vec!["trk_10", "trk_11", "trk_12"]);
        assert_eq!(q.current_track().unwrap().0, "trk_10");
    }

    #[test]
    fn insert_next_lands_directly_after_current_in_order() {
        let mut q = Queue::new();
        let mut r = rng(3);
        q.replace(tids(3), Some(0), &mut r);
        let added = q.insert_next(&[TrackId::from_raw("trk_x")], &mut r);
        assert_eq!(added.len(), 1);
        assert_eq!(ids(&q), vec!["trk_0", "trk_x", "trk_1", "trk_2"]);
        assert_eq!(q.current_track().unwrap().0, "trk_0");
        let a = q.advance_manual(&mut r);
        assert_eq!(a, AdvanceOutcome::Play(TrackId::from_raw("trk_x")));
        // inserting with no current selects the inserted track
        let mut q2 = Queue::new();
        q2.insert_next(&tids(2), &mut r);
        assert_eq!(ids(&q2), vec!["trk_0", "trk_1"]);
        assert_eq!(q2.current_index(), Some(0));
    }

    #[test]
    fn remove_current_advances_pointer() {
        let mut q = Queue::new();
        let mut r = rng(4);
        q.replace(tids(3), Some(1), &mut r);
        let removed = q.remove(1).unwrap();
        assert_eq!(removed.0, "trk_1");
        assert_eq!(q.len(), 2);
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current_track().unwrap().0, "trk_2");
        // removing last current selects the previous last
        let removed = q.remove(1).unwrap();
        assert_eq!(removed.0, "trk_2");
        assert_eq!(q.current_track().unwrap().0, "trk_0");
        // removing the last item clears current
        q.remove(0).unwrap();
        assert_eq!(q.len(), 0);
        assert_eq!(q.current_index(), None);
        assert!(matches!(q.remove(0), Err(QueueError::IndexOutOfRange { .. })));
    }

    #[test]
    fn move_keeps_current_track_identity() {
        let mut q = Queue::new();
        let mut r = rng(5);
        q.replace(tids(4), Some(1), &mut r);
        sandbox_move(&mut q);
        assert_eq!(ids(&q), vec!["trk_1", "trk_0", "trk_2", "trk_3"]);
        assert_eq!(q.current_track().unwrap().0, "trk_1");
        assert_eq!(q.current_index(), Some(0));
        assert!(matches!(q.move_item(0, 9), Err(QueueError::IndexOutOfRange { .. })));
        // no-op move does not create an undo step
        let depth = q.undo_depth();
        q.move_item(2, 2).unwrap();
        assert_eq!(q.undo_depth(), depth);
    }

    fn sandbox_move(q: &mut Queue) {
        // from=1 to=0 moves trk_1 to the front
        q.move_item(1, 0).unwrap();
    }

    #[test]
    fn clear_and_undo_restore_everything() {
        let mut q = Queue::new();
        let mut r = rng(6);
        q.replace(tids(3), Some(2), &mut r);
        q.append(&[TrackId::from_raw("trk_9")], &mut r);
        q.clear();
        assert!(q.is_empty());
        assert_eq!(q.current_index(), None);
        q.undo(&mut r).unwrap();
        assert_eq!(ids(&q), vec!["trk_0", "trk_1", "trk_2", "trk_9"]);
        assert_eq!(q.current_index(), Some(2));
        // undo is multi-level
        q.undo(&mut r).unwrap();
        assert_eq!(ids(&q), vec!["trk_0", "trk_1", "trk_2"]);
        q.undo(&mut r).unwrap();
        assert!(q.is_empty());
    }

    #[test]
    fn undo_depth_is_bounded() {
        let mut q = Queue::new();
        let mut r = rng(7);
        for i in 0..(MAX_UNDO_DEPTH + 10) {
            q.append(&[TrackId::from_raw(format!("trk_{i}"))], &mut r);
        }
        assert_eq!(q.undo_depth(), MAX_UNDO_DEPTH);
    }

    #[test]
    fn sequential_end_stops_and_repeat_all_wraps() {
        let mut q = Queue::new();
        let mut r = rng(8);
        q.replace(tids(2), Some(0), &mut r);
        assert_eq!(q.advance_on_end(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_1")));
        assert_eq!(q.advance_on_end(&mut r), AdvanceOutcome::Stop);
        assert_eq!(q.current_track().unwrap().0, "trk_1");
        q.set_mode(PlayMode::RepeatAll, &mut r);
        assert_eq!(q.advance_on_end(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_0")));
        assert_eq!(q.advance_manual(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_1")));
    }

    #[test]
    fn repeat_one_repeats_on_end_but_next_moves_on() {
        let mut q = Queue::new();
        let mut r = rng(9);
        q.replace(tids(3), Some(1), &mut r);
        q.set_mode(PlayMode::RepeatOne, &mut r);
        assert_eq!(q.advance_on_end(&mut r), AdvanceOutcome::Repeat);
        assert_eq!(q.current_track().unwrap().0, "trk_1");
        assert_eq!(q.advance_manual(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_2")));
        assert_eq!(q.advance_manual(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_0")));
    }

    #[test]
    fn previous_restarts_late_track_and_wraps_when_repeating() {
        let mut q = Queue::new();
        let mut r = rng(10);
        q.replace(tids(3), Some(1), &mut r);
        assert_eq!(q.previous(10_000, 3_000, true, &mut r), PrevOutcome::Restart);
        assert_eq!(q.current_track().unwrap().0, "trk_1");
        assert_eq!(q.previous(1_000, 3_000, true, &mut r), PrevOutcome::Play(TrackId::from_raw("trk_0")));
        // first track: restart
        assert_eq!(q.previous(100, 3_000, true, &mut r), PrevOutcome::Restart);
        q.set_mode(PlayMode::RepeatAll, &mut r);
        assert_eq!(q.previous(100, 3_000, true, &mut r), PrevOutcome::Play(TrackId::from_raw("trk_2")));
    }

    #[test]
    fn shuffle_cycle_covers_every_track_once() {
        for seed in 0..200u64 {
            let mut q = Queue::new();
            let mut r = rng(seed);
            q.replace(tids(8), None, &mut r);
            q.set_mode(PlayMode::Shuffle, &mut r);
            let mut seen: Vec<String> = Vec::new();
            let first = q.current_track().unwrap().0.clone();
            seen.push(first);
            for _ in 0..7 {
                match q.advance_on_end(&mut r) {
                    AdvanceOutcome::Play(t) => seen.push(t.0),
                    other => panic!("unexpected {other:?}"),
                }
            }
            let unique: HashSet<&String> = seen.iter().collect();
            assert_eq!(unique.len(), 8, "seed {seed}: every track once per cycle, got {seen:?}");
            // 8th advance starts a new cycle, avoiding the previous two tracks.
            let next = match q.advance_on_end(&mut r) {
                AdvanceOutcome::Play(t) => t.0,
                other => panic!("unexpected {other:?}"),
            };
            assert_ne!(next, seen[7], "seed {seed}: cycle boundary repeated last track");
            assert_ne!(next, seen[6], "seed {seed}: cycle boundary repeated second-last track");
        }
    }

    #[test]
    fn shuffle_first_track_distribution_is_reasonably_uniform() {
        let n = 6usize;
        let rounds = 6000usize;
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut r = rng(42);
        for _ in 0..rounds {
            let mut q = Queue::new();
            q.replace(tids(n), None, &mut r);
            q.set_mode(PlayMode::Shuffle, &mut r);
            // current is trk_0 (first); advance once to sample the next track
            match q.advance_on_end(&mut r) {
                AdvanceOutcome::Play(t) => *counts.entry(t.0).or_default() += 1,
                _ => unreachable!(),
            }
        }
        // trk_0 cannot be second in the cycle; the other 5 should be ~uniform.
        assert!(!counts.contains_key("trk_0"));
        let expected = rounds as f64 / (n - 1) as f64;
        for i in 1..n {
            let c = *counts.get(&format!("trk_{i}")).unwrap_or(&0) as f64;
            let rel = (c - expected).abs() / expected;
            assert!(rel < 0.12, "trk_{i}: count {c}, expected ~{expected}, rel err {rel}");
        }
        // Overall coverage: every non-first track must be able to lead a new cycle.
        let mut lead_counts: HashMap<String, usize> = HashMap::new();
        for _ in 0..3000 {
            let mut q = Queue::new();
            q.replace(tids(n), Some(3), &mut r);
            q.set_mode(PlayMode::Shuffle, &mut r);
            for _ in 0..n {
                q.advance_on_end(&mut r);
            }
            let lead = q.current_track().unwrap().0.clone();
            *lead_counts.entry(lead).or_default() += 1;
        }
        assert!(lead_counts.len() >= n - 1, "new cycle leads should cover all tracks: {lead_counts:?}");
    }

    #[test]
    fn shuffle_handles_small_queues() {
        let mut r = rng(77);
        // single track: keeps repeating, never panics
        let mut q = Queue::new();
        q.replace(tids(1), None, &mut r);
        q.set_mode(PlayMode::Shuffle, &mut r);
        for _ in 0..4 {
            assert_eq!(q.advance_on_end(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_0")));
        }
        // two tracks alternate
        let mut q = Queue::new();
        q.replace(tids(2), None, &mut r);
        q.set_mode(PlayMode::Shuffle, &mut r);
        let mut prev = q.current_track().unwrap().0.clone();
        for _ in 0..20 {
            let next = match q.advance_on_end(&mut r) {
                AdvanceOutcome::Play(t) => t.0,
                other => panic!("unexpected {other:?}"),
            };
            assert_ne!(next, prev, "two-track shuffle must alternate");
            prev = next;
        }
    }

    #[test]
    fn shuffle_insert_next_plays_inserted_first() {
        let mut q = Queue::new();
        let mut r = rng(11);
        q.replace(tids(5), Some(2), &mut r);
        q.set_mode(PlayMode::Shuffle, &mut r);
        q.insert_next(&[TrackId::from_raw("trk_n1"), TrackId::from_raw("trk_n2")], &mut r);
        assert_eq!(q.current_track().unwrap().0, "trk_2");
        assert_eq!(q.advance_on_end(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_n1")));
        assert_eq!(q.advance_on_end(&mut r), AdvanceOutcome::Play(TrackId::from_raw("trk_n2")));
        // after the inserted ones, the original cycle order resumes: 3, 4, 0, 1
        let mut rest = vec![];
        for _ in 0..4 {
            if let AdvanceOutcome::Play(t) = q.advance_on_end(&mut r) {
                rest.push(t.0);
            }
        }
        let set: HashSet<&String> = rest.iter().collect();
        assert_eq!(set.len(), 4);
        assert!(!rest.contains(&"trk_2".to_string()));
    }

    #[test]
    fn shuffle_remove_current_follows_cycle_and_never_dangles() {
        let mut q = Queue::new();
        let mut r = rng(12);
        q.replace(tids(5), Some(0), &mut r);
        q.set_mode(PlayMode::Shuffle, &mut r);
        // remove current (display index 0)
        let cur_idx = q.current_index().unwrap();
        let _ = q.remove(cur_idx).unwrap();
        assert_eq!(q.len(), 4);
        let cur_uid = q.current_uid().unwrap();
        assert!(q.shuffle_order().contains(&cur_uid));
        assert_eq!(q.shuffle_cursor(), q.shuffle_order().iter().position(|u| *u == cur_uid).unwrap());
        // keep removing current until empty
        loop {
            if q.is_empty() {
                break;
            }
            let idx = q.current_index().expect("current must exist while non-empty");
            q.remove(idx).unwrap();
            if !q.is_empty() {
                let uid = q.current_uid().expect("current must exist while non-empty");
                assert!(q.entries().iter().any(|e| e.uid == uid));
            }
        }
        assert_eq!(q.current_index(), None);
    }

    #[test]
    fn snapshot_roundtrip_and_repair() {
        let mut q = Queue::new();
        let mut r = rng(13);
        q.replace(tids(4), Some(2), &mut r);
        q.set_mode(PlayMode::Shuffle, &mut r);
        q.advance_on_end(&mut r);
        let snap = q.snapshot();
        let restored = Queue::from_snapshot(snap.clone());
        assert_eq!(restored.snapshot(), snap);
        assert_eq!(restored.current_track(), q.current_track());
        // corrupt snapshot: dangling uids in shuffle order and missing current
        let mut bad = snap.clone();
        bad.shuffle_order.push(9999);
        bad.current_uid = Some(9999);
        let repaired = Queue::from_snapshot(bad);
        assert!(repaired.current_uid().is_some());
        assert!(!repaired.shuffle_order().contains(&9999));
        assert_eq!(repaired.shuffle_order().len(), 4);
    }

    #[test]
    fn jump_selects_item_and_shuffle_prev_follows_history() {
        let mut q = Queue::new();
        let mut r = rng(14);
        q.replace(tids(5), Some(0), &mut r);
        q.set_mode(PlayMode::Shuffle, &mut r);
        let n1 = match q.advance_on_end(&mut r) { AdvanceOutcome::Play(t) => t, _ => unreachable!() };
        let n2 = match q.advance_on_end(&mut r) { AdvanceOutcome::Play(t) => t, _ => unreachable!() };
        assert_eq!(q.previous(0, 3000, true, &mut r), PrevOutcome::Play(n1.clone()));
        assert_eq!(q.previous(0, 3000, true, &mut r), PrevOutcome::Play("trk_0".into()));
        assert_eq!(q.previous(0, 3000, true, &mut r), PrevOutcome::Restart);
        // jump moves shuffle cursor to target
        q.jump(3).unwrap();
        assert_eq!(q.current_track().unwrap().0, "trk_3");
        let pos = q.shuffle_order().iter().position(|u| *u == q.current_uid().unwrap()).unwrap();
        assert_eq!(q.shuffle_cursor(), pos);
        // manual next after jump follows cycle from there
        let _ = q.advance_manual(&mut r);
        assert_ne!(q.current_track().unwrap().0, "trk_3");
        let _ = n2;
    }
}
