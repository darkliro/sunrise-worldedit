//! Borrow-safe command context.
//!
//! A context owns the disjoint borrows a handler needs: the service state, the
//! world, the message sink and the accumulating response. Command modules never
//! touch the service's internal plumbing directly.

use glam::IVec3;

use crate::commands::{PendingEdit, WorldEditService};
use crate::config::WorldEditConfig;
use crate::editor::{EditJob, JobPhase};
use crate::error::{Result, WorldEditError};
use crate::types::{CuboidSelection, SessionStore};
use crate::world::{MessageSink, WorldEditWorld};

use super::args::{AxisDirection, nearest_facing, parse_position};
use super::registry::{CommandResponse, Permit};

/// The per-invocation state handed to a command handler.
pub struct CommandContext<'a> {
    pub player: &'a str,
    pub args: &'a [String],
    pub service: &'a mut WorldEditService,
    pub world: &'a mut dyn WorldEditWorld,
    pub out: &'a mut dyn MessageSink,
    pub response: &'a mut CommandResponse,
}

impl CommandContext<'_> {
    /// The per-player session store.
    pub fn sessions(&self) -> &SessionStore {
        &self.service.sessions
    }

    /// The mutable per-player session store.
    pub fn sessions_mut(&mut self) -> &mut SessionStore {
        &mut self.service.sessions
    }

    /// The effective configuration this service was built from.
    pub fn config(&self) -> &WorldEditConfig {
        &self.service.config
    }

    /// Send a message to the player and record it in the response.
    pub fn reply(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.out.send(&message);
        self.response.messages.push(message);
    }

    /// The selection for a world edit, refusing one made in another dimension.
    pub fn edit_selection(&self, world_id: &str) -> Result<CuboidSelection> {
        let selection = self
            .service
            .sessions
            .selection(self.player)
            .cloned()
            .ok_or(WorldEditError::NoSelection)?;
        if selection.world_id != world_id {
            return Err(WorldEditError::NotFound(format!(
                "selection in {} (current world is {world_id})",
                selection.world_id
            )));
        }
        Ok(selection)
    }

    /// The player's selection or [`WorldEditError::NoSelection`].
    pub fn selection_or_err(&self) -> Result<CuboidSelection> {
        self.service
            .sessions
            .selection(self.player)
            .cloned()
            .ok_or(WorldEditError::NoSelection)
    }

    /// The player's selection size limit.
    pub fn effective_limit(&self) -> Option<u64> {
        self.service.limit.or(self.service.config.max_volume)
    }

    /// Refuse a selection larger than the effective limit or one the host
    /// protection seam denies.
    pub fn check_volume(&self, selection: &CuboidSelection) -> Result<()> {
        if let Some(limit) = self.effective_limit() {
            let volume = selection.volume();
            if volume > limit {
                return Err(WorldEditError::LimitExceeded { volume, limit });
            }
        }
        if !selection.world_id.is_empty()
            && !self
                .world
                .can_edit_region(self.player, selection.min(), selection.max())
        {
            return Err(WorldEditError::PermissionDenied(
                "sunrise.worldedit.protection".to_owned(),
            ));
        }
        Ok(())
    }

    /// The named direction closest to where the player looks.
    pub(crate) fn facing_direction(&self) -> Option<AxisDirection> {
        self.service
            .facing
            .get(self.player)
            .copied()
            .map(nearest_facing)
    }

    /// The coordinates written on the command line, or the player's pose.
    pub fn position_argument(&self) -> Result<IVec3> {
        if self.args.is_empty() {
            self.service
                .positions
                .get(self.player)
                .copied()
                .ok_or_else(|| {
                    WorldEditError::Usage(
                        "player position unknown; pass x y z or set the player pose".to_owned(),
                    )
                })
        } else {
            parse_position(self.args)
        }
    }

    /// Run a job now, or queue it when it is larger than one tick's budget.
    pub fn queue_or_run(&mut self, mut job: EditJob, record_history: bool) -> Result<()> {
        // A deferred job has no history yet, so it can never finish inside this
        // call, even in fast mode: queue it and let the tick loop wait.
        if let JobPhase::WaitingForChunks { missing, .. } = &job.phase {
            let missing_count = missing.len();
            let label = job.history.label.clone();
            self.service.pending.push_back(PendingEdit {
                player: self.player.to_owned(),
                job,
                record_history,
                label,
            });
            self.reply(if missing_count == 1 {
                "Queued edit (waiting for 1 chunk)".to_owned()
            } else {
                format!("Queued edit (waiting for {missing_count} chunks)")
            });
            return Ok(());
        }

        let total = job.history.len();
        if self.service.fast || total <= self.service.engine.budget_per_tick {
            let changed = {
                let Self { service, world, .. } = self;
                service.engine.run(*world, &mut job)?;
                job.applied
            };
            if record_history && !job.history.is_empty() {
                self.service
                    .sessions
                    .history_mut(self.player)
                    .record(job.history);
            }
            self.response.blocks_changed = self.response.blocks_changed.saturating_add(changed);
            self.reply(if changed == 0 {
                "No blocks changed".to_owned()
            } else {
                format!("{changed} blocks changed")
            });
        } else {
            let label = job.history.label.clone();
            self.service.pending.push_back(PendingEdit {
                player: self.player.to_owned(),
                job,
                record_history,
                label,
            });
            self.reply(format!("Queued {total} blocks"));
        }
        Ok(())
    }
}

/// The inputs a command needs to produce argument completions.
pub struct CompletionContext<'a> {
    pub player: &'a str,
    pub tokens: &'a [String],
    pub current: &'a str,
    /// How many complete arguments precede `current`.
    pub arg_index: usize,
    pub permit: &'a dyn Permit,
    pub service: &'a WorldEditService,
}

impl CompletionContext<'_> {
    /// Push saved module names matching `prefix`.
    pub fn push_modules(&self, out: &mut Vec<String>, prefix: &str) {
        for name in self.service.modules.list().unwrap_or_default() {
            if name.starts_with(prefix) {
                out.push(name);
            }
        }
    }

    /// Push mounted world names matching `prefix`.
    pub fn push_mounts(&self, out: &mut Vec<String>, prefix: &str) {
        for name in self.service.mounts.keys() {
            if name.starts_with(prefix) {
                out.push(name.clone());
            }
        }
    }
}
