//! The `//...`, `//schem`, `/module` and `/import` command tree.
//!
//! The command handlers themselves live in [`crate::command`]; this module
//! keeps the service state and the host-facing entry points.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use glam::IVec3;

use crate::anvil_import::{Clipper, SoloWorld};
use crate::command::context::CommandContext;
use crate::command::registry::{canonical_command, find, permission_for, unknown_command};
use crate::config::WorldEditConfig;
use crate::editor::{EditEngine, EditJob};
use crate::error::Result;
use crate::modules::ModuleLibrary;
use crate::studio::Studio;
use crate::types::{CuboidSelection, SessionStore};
use crate::visuals::SelectionVisualizer;
use crate::wand::{ClickButton, WandAction, WandState};
use crate::world::{MessageSink, ParticleSink, WorldEditWorld};

pub use crate::command::args::tokenize;
pub use crate::command::registry::{CommandOutcome, CommandResponse, Permit};

/// A job that outgrew the per-tick budget and is advanced by [`WorldEditService::tick_world`].
#[derive(Clone, Debug)]
pub struct PendingEdit {
    pub player: String,
    pub job: EditJob,
    pub record_history: bool,
    pub label: String,
}

pub struct WorldEditService {
    pub engine: EditEngine,
    pub sessions: SessionStore,
    pub modules: ModuleLibrary,
    pub studio: Studio,
    pub visuals: SelectionVisualizer,
    pub clippers: HashMap<String, Clipper>,
    pub mounts: HashMap<String, SoloWorld>,
    /// Where each player last stood, used by the coordinate-less commands.
    pub positions: HashMap<String, IVec3>,
    /// Each player's yaw in degrees (0 = south, 90 = west, 180 = north, 270 = east).
    pub facing: HashMap<String, f32>,
    /// Per-player wand state.
    pub wands: HashMap<String, WandState>,
    /// The item id `//wand` gives out.
    pub wand_item: String,
    /// Amount `//expand`/`//contract` use when no number is written.
    pub default_expand: i32,
    /// The effective configuration this service was built from.
    pub config: WorldEditConfig,
    /// Jobs waiting for the next tick.
    pub pending: VecDeque<PendingEdit>,
    /// The player's `//limit`; `None` falls back to [`WorldEditConfig::max_volume`].
    pub limit: Option<u64>,
    /// Whether jobs run synchronously regardless of size.
    pub fast: bool,
    /// The dimension of the most recent selection, for wand clicks.
    last_world: String,
}

impl WorldEditService {
    pub fn new(modules_root: impl AsRef<Path>) -> Self {
        let config = WorldEditConfig {
            modules_dir: modules_root.as_ref().to_path_buf(),
            ..WorldEditConfig::default()
        };
        Self::with_config(config)
    }

    pub fn with_config(config: WorldEditConfig) -> Self {
        let engine = EditEngine::with_limit(config.budget_per_tick, config.max_volume);
        let mut visuals = SelectionVisualizer::default();
        visuals.set_interval(config.particle_interval);
        Self {
            engine,
            sessions: SessionStore::default(),
            modules: ModuleLibrary::new(&config.modules_dir),
            studio: Studio::new(),
            visuals,
            clippers: HashMap::new(),
            mounts: HashMap::new(),
            positions: HashMap::new(),
            facing: HashMap::new(),
            wands: HashMap::new(),
            wand_item: config.wand_item.clone(),
            default_expand: config.default_expand,
            limit: config.max_volume,
            fast: config.fast,
            config,
            pending: VecDeque::new(),
            last_world: "minecraft:overworld".to_owned(),
        }
    }

    pub fn execute(
        &mut self,
        player: &str,
        input: &str,
        permit: &dyn Permit,
        world: &mut dyn WorldEditWorld,
        out: &mut dyn MessageSink,
    ) -> Result<CommandResponse> {
        let mut tokens = tokenize(input.trim())?;
        if tokens.is_empty() {
            return Err(unknown_command(""));
        }
        let command = canonical_command(&tokens.remove(0));
        let node = permission_for(&command).ok_or_else(|| unknown_command(&command))?;
        if !permit.allowed(player, node) {
            return Err(crate::error::WorldEditError::PermissionDenied(
                node.to_owned(),
            ));
        }
        let command = find(&command).ok_or_else(|| unknown_command(&command))?;
        let args = tokens;
        let mut response = CommandResponse::default();
        let mut ctx = CommandContext {
            player,
            args: &args,
            service: self,
            world,
            out,
            response: &mut response,
        };
        command.execute(&mut ctx)
    }

    /// Host convenience alias for [`Self::execute`].
    pub fn handle_command(
        &mut self,
        player: &str,
        input: &str,
        permit: &dyn Permit,
        world: &mut dyn WorldEditWorld,
        out: &mut dyn MessageSink,
    ) -> Result<CommandResponse> {
        self.execute(player, input, permit, world, out)
    }

    /// Tell the service where a player stands; coordinate-less commands use it.
    pub fn set_player_pose(&mut self, player: &str, pos: IVec3) {
        self.positions.insert(player.to_owned(), pos);
    }

    /// Alias for [`Self::set_player_pose`].
    pub fn set_player_position(&mut self, player: &str, pos: IVec3) {
        self.set_player_pose(player, pos);
    }

    /// The last known position of a player.
    pub fn position(&self, player: &str) -> Option<IVec3> {
        self.positions.get(player).copied()
    }

    /// Tell the service where a player looks, as a yaw in degrees.
    pub fn set_player_facing(&mut self, player: &str, yaw: f32) {
        self.facing.insert(player.to_owned(), yaw.rem_euclid(360.0));
    }

    /// A player's yaw in degrees, if a host has reported it.
    pub fn facing(&self, player: &str) -> Option<f32> {
        self.facing.get(player).copied()
    }

    pub fn set_selection(&mut self, player: &str, selection: CuboidSelection) {
        self.last_world = selection.world_id.clone();
        self.visuals.set(player, selection.clone());
        self.sessions
            .selections
            .insert(player.to_owned(), selection);
    }

    pub fn selection(&self, player: &str) -> Option<&CuboidSelection> {
        self.sessions.selection(player)
    }

    /// A wand click: select `pos1` for a left click and `pos2` for a right one.
    ///
    /// Shift is passed through and recorded; the host uses it for whole-chunk
    /// clipper selections, but a wand click still picks a corner.
    pub fn on_wand_click(
        &mut self,
        player: &str,
        button: ClickButton,
        pos: IVec3,
        shift: bool,
        tick: u64,
    ) -> WandAction {
        let item_id = self.wand_item.clone();
        let action = {
            let wand = self.wands.entry(player.to_owned()).or_insert_with(|| {
                let mut wand = WandState::new();
                wand.item_id = item_id;
                wand
            });
            wand.click(button, pos, shift, tick)
        };

        let existing = self.sessions.selection(player).cloned();
        let world_id = existing
            .as_ref()
            .map(|selection| selection.world_id.clone())
            .unwrap_or_else(|| {
                if self.last_world.is_empty() {
                    "minecraft:overworld".to_owned()
                } else {
                    self.last_world.clone()
                }
            });
        let mut selection =
            existing.unwrap_or_else(|| CuboidSelection::new(world_id.clone(), pos, pos));
        selection.world_id = world_id;
        match action {
            WandAction::SetPos1(corner) => selection.pos1 = corner,
            WandAction::SetPos2(corner) => selection.pos2 = corner,
            WandAction::Ignored => {}
        }
        self.set_selection(player, selection);
        action
    }

    /// A clipper click: shift selects the whole chunk instead of one corner.
    pub fn on_clipper_click(&mut self, player: &str, button: ClickButton, pos: IVec3, shift: bool) {
        let clipper = self.clippers.entry(player.to_owned()).or_default();
        clipper.set_corner(pos, button == ClickButton::Right, shift);
    }

    pub fn on_disconnect(&mut self, player: &str) {
        self.sessions.remove_player(player);
        self.visuals.remove(player);
        self.clippers.remove(player);
        self.wands.remove(player);
        self.positions.remove(player);
        self.facing.remove(player);
        self.pending.retain(|edit| edit.player != player);
    }

    pub fn tick(&mut self, tick: u64, sink: &mut dyn ParticleSink) {
        self.visuals.tick(tick, sink);
    }

    /// Advance queued edits and redraw selection particles. Returns the number
    /// of blocks written this tick. Hosts running a real world call this; tests
    /// that only check particles can keep calling [`Self::tick`].
    pub fn tick_world(
        &mut self,
        tick: u64,
        world: &mut dyn WorldEditWorld,
        sink: &mut dyn ParticleSink,
    ) -> usize {
        let budget = self.engine.budget_per_tick.max(1);
        let mut queued = std::mem::take(&mut self.pending);
        let mut still_pending = VecDeque::with_capacity(queued.len());
        let mut written = 0usize;
        while let Some(mut edit) = queued.pop_front() {
            let before = edit.job.applied;
            let done = self.engine.advance(world, &mut edit.job, budget);
            written += edit.job.applied.saturating_sub(before);
            if done {
                if edit.record_history && !edit.job.history.is_empty() {
                    self.sessions
                        .history_mut(&edit.player)
                        .record(edit.job.history);
                }
            } else {
                still_pending.push_back(edit);
            }
        }
        self.pending = still_pending;
        self.tick(tick, sink);
        written
    }

    /// Command, module and mount completions for an in-progress input.
    pub fn complete(&self, player: &str, input: &str, permit: &dyn Permit) -> Vec<String> {
        crate::command::completion::complete(self, player, input, permit)
    }
}
