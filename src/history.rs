//! Per-player undo and redo stacks.

use std::collections::HashMap;

use crate::error::Result;
use crate::types::{EditHistory, HistoryDirection, HistoryEntry};
use crate::world::WorldEditWorld;

/// Whether a history entry was recorded against the same world.
pub use crate::editor::history_matches_world;

#[derive(Default)]
pub struct HistoryStore {
    histories: HashMap<String, EditHistory>,
}

impl HistoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, player: &str) -> Option<&EditHistory> {
        self.histories.get(player)
    }

    pub fn get_mut(&mut self, player: &str) -> &mut EditHistory {
        self.histories.entry(player.to_owned()).or_default()
    }

    pub fn record(&mut self, player: &str, entry: HistoryEntry) {
        self.get_mut(player).record(entry);
    }

    pub fn pop_undo(&mut self, player: &str) -> Option<HistoryEntry> {
        self.histories.get_mut(player)?.pop_undo()
    }

    pub fn pop_redo(&mut self, player: &str) -> Option<HistoryEntry> {
        self.histories.get_mut(player)?.pop_redo()
    }

    pub fn push_redo(&mut self, player: &str, entry: HistoryEntry) {
        self.get_mut(player).push_redo(entry);
    }

    pub fn push_undo(&mut self, player: &str, entry: HistoryEntry) {
        self.get_mut(player).push_undo(entry);
    }

    pub fn remove_player(&mut self, player: &str) {
        self.histories.remove(player);
    }

    pub fn clear(&mut self, player: &str) {
        if let Some(history) = self.histories.get_mut(player) {
            history.clear();
        }
    }
}

/// Replay a stored edit synchronously, returning how many blocks were applied.
///
/// The budget is unbounded here: callers that need to spread the work across
/// ticks use [`crate::editor::apply_history_entry`] with an explicit budget.
pub fn replay_history(
    world: &mut dyn WorldEditWorld,
    entry: &HistoryEntry,
    direction: HistoryDirection,
) -> Result<usize> {
    crate::editor::apply_history_entry(world, entry, direction, usize::MAX)
}
