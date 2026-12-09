//! Chunk-grouped, budgeted block editing and clipboard transforms.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::pattern::{mask_matches, parse_block_state, transform_module};
use crate::types::{
    BlockChange, BlockMask, BlockPattern, Clipboard, CuboidSelection, FlipAxis, HistoryDirection,
    HistoryEntry, MaskContext, ModularBlock, Nbt, ParsedState, PasteOptions, Rotation, Rotation3,
    StateTransform, StoredBlock,
};
use crate::world::{ChunkReadiness, WorldEditWorld, chunk_of, chunks_of};

/// The fixed seed for the deterministic per-position pattern rolls.
const PATTERN_SEED: u64 = 0x5DEE_CE66_D1CE_4E5B;

/// The default number of ticks an edit waits for its chunks before giving up.
const DEFAULT_CHUNK_TIMEOUT_TICKS: u32 = 600;

#[derive(Clone, Debug)]
pub struct ChunkBatch {
    pub chunk: (i32, i32),
    pub changes: Vec<BlockChange>,
}

/// A deferred change builder: it reads the world only once its chunks are
/// ready. `Fn` (not `FnOnce`) so a job stays cloneable; it captures owned
/// inputs and a copy of the engine.
type DeferredBuild = Arc<dyn Fn(&mut dyn WorldEditWorld) -> Result<EditJob> + Send + Sync>;

/// Where an edit job is in its lifecycle.
#[derive(Clone)]
pub enum JobPhase {
    /// The changes are built and waiting in [`EditJob::batches`].
    Ready,
    /// The selection's chunks were requested and are not editable yet. The job
    /// builds its changes through `build` once the host reports readiness, so
    /// no builder ever reads an unloaded chunk and silently drops positions.
    WaitingForChunks {
        /// Every chunk this job asked for; released when the job leaves this
        /// phase.
        requested: Vec<(i32, i32)>,
        /// The chunks still pending, as last reported by the host.
        missing: Vec<(i32, i32)>,
        /// How many `advance` calls have seen this job wait.
        waited: u32,
        build: DeferredBuild,
    },
}

impl fmt::Debug for JobPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ready => f.write_str("Ready"),
            Self::WaitingForChunks {
                requested,
                missing,
                waited,
                ..
            } => f
                .debug_struct("WaitingForChunks")
                .field("requested", requested)
                .field("missing", missing)
                .field("waited", waited)
                .finish_non_exhaustive(),
        }
    }
}

impl JobPhase {
    pub fn is_waiting(&self) -> bool {
        matches!(self, Self::WaitingForChunks { .. })
    }
}

#[derive(Clone, Debug)]
pub struct EditJob {
    pub history: HistoryEntry,
    pub applied: usize,
    pub batches: VecDeque<ChunkBatch>,
    pub done: bool,
    /// The lifecycle state; [`JobPhase::WaitingForChunks`] means the batches
    /// above are not built yet.
    pub phase: JobPhase,
    /// The first error met while waiting for chunks or writing, if any.
    ///
    /// A host that only looks at [`EditJob::done`] (the command tick does) still
    /// sees the job stop and a failed edit is never recorded as history; a host
    /// with a message sink should report this to the player.
    pub error: Option<WorldEditError>,
}

#[derive(Clone, Debug)]
pub struct EditEngine {
    pub budget_per_tick: usize,
    pub max_volume: Option<u64>,
    /// How many ticks a job may wait for its chunks before [`EditJob::error`]
    /// reports a [`WorldEditError::ChunkTimeout`].
    pub chunk_timeout_ticks: u32,
}

impl Default for EditEngine {
    fn default() -> Self {
        Self {
            budget_per_tick: 8192,
            max_volume: None,
            chunk_timeout_ticks: DEFAULT_CHUNK_TIMEOUT_TICKS,
        }
    }
}

impl EditEngine {
    pub fn new(budget_per_tick: usize) -> Self {
        Self {
            budget_per_tick: budget_per_tick.max(1),
            max_volume: None,
            chunk_timeout_ticks: DEFAULT_CHUNK_TIMEOUT_TICKS,
        }
    }

    pub fn with_limit(budget_per_tick: usize, max_volume: Option<u64>) -> Self {
        Self {
            budget_per_tick: budget_per_tick.max(1),
            max_volume,
            chunk_timeout_ticks: DEFAULT_CHUNK_TIMEOUT_TICKS,
        }
    }

    /// Reject a selection larger than the configured edit limit.
    pub fn check_volume(&self, selection: &CuboidSelection) -> Result<()> {
        if let Some(limit) = self.max_volume {
            let volume = selection.volume();
            if volume > limit {
                return Err(WorldEditError::LimitExceeded { volume, limit });
            }
        }
        Ok(())
    }

    /// Ask the host to make every chunk of `selection` editable.
    ///
    /// `Ok(None)` means the job can build now; `Ok(Some(missing))` means those
    /// chunks are being loaded and the job must defer its build; `Err` is a
    /// permanent refusal (a chunk this host can never edit).
    fn selection_ready(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
    ) -> Result<Option<Vec<(i32, i32)>>> {
        request_chunks(world, &chunks_of(selection))
    }

    pub fn set(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        pattern: &BlockPattern,
        label: &str,
    ) -> Result<EditJob> {
        self.fill(world, selection, pattern, label, FillShape::All)
    }

    pub fn replace(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        mask: Option<&BlockMask>,
        pattern: &BlockPattern,
        label: &str,
    ) -> Result<EditJob> {
        self.check_volume(selection)?;
        ensure_world(world, selection)?;
        ensure_pattern(pattern)?;
        let chunks = chunks_of(selection);
        let Some(missing) = request_chunks(world, &chunks)? else {
            return Ok(self.build_replace(world, selection, mask, pattern, label));
        };
        let engine = self.clone();
        let selection = selection.clone();
        let mask = mask.cloned();
        let pattern = pattern.clone();
        let build_label = label.to_owned();
        Ok(pending_job(
            label,
            world.world_id(),
            chunks,
            missing,
            move |world| {
                Ok(engine.build_replace(world, &selection, mask.as_ref(), &pattern, &build_label))
            },
        ))
    }

    fn build_replace(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        mask: Option<&BlockMask>,
        pattern: &BlockPattern,
        label: &str,
    ) -> EditJob {
        let mut changes = Vec::new();
        for pos in selection.iter() {
            let Some(before) = world.stored_block(pos) else {
                continue;
            };
            let Ok(current) = parse_block_state(&before.state) else {
                continue;
            };
            let matches = match mask {
                Some(mask) => mask_matches(mask, &current),
                None => !current.is_air(),
            };
            if !matches {
                continue;
            }
            let Some(state) = pick_state(pattern, pos) else {
                continue;
            };
            let after = StoredBlock {
                state: state.canonical(),
                nbt: None,
            };
            changes.push(BlockChange {
                pos,
                before: Some(before),
                after: Some(after),
            });
        }
        make_job(label, world.world_id(), changes)
    }

    pub fn walls(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        pattern: &BlockPattern,
        label: &str,
    ) -> Result<EditJob> {
        self.fill(world, selection, pattern, label, FillShape::Walls)
    }

    pub fn outline(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        pattern: &BlockPattern,
        label: &str,
    ) -> Result<EditJob> {
        self.fill(world, selection, pattern, label, FillShape::Outline)
    }

    /// Replace the hollow interior with air, optionally filling the shell.
    pub fn hollow(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        thickness: i32,
        pattern: Option<&BlockPattern>,
        label: &str,
    ) -> Result<EditJob> {
        self.check_volume(selection)?;
        ensure_world(world, selection)?;
        if thickness < 1 {
            return Err(WorldEditError::Parse(
                "hollow thickness must be at least 1".to_owned(),
            ));
        }
        if let Some(pattern) = pattern {
            ensure_pattern(pattern)?;
        }
        let chunks = chunks_of(selection);
        let Some(missing) = request_chunks(world, &chunks)? else {
            return Ok(self.build_hollow(world, selection, thickness, pattern, label));
        };
        let engine = self.clone();
        let selection = selection.clone();
        let pattern = pattern.cloned();
        let build_label = label.to_owned();
        Ok(pending_job(
            label,
            world.world_id(),
            chunks,
            missing,
            move |world| {
                Ok(engine.build_hollow(
                    world,
                    &selection,
                    thickness,
                    pattern.as_ref(),
                    &build_label,
                ))
            },
        ))
    }

    fn build_hollow(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        thickness: i32,
        pattern: Option<&BlockPattern>,
        label: &str,
    ) -> EditJob {
        let (min, max) = (selection.min(), selection.max());
        let mut changes = Vec::new();
        for pos in selection.iter() {
            let interior = pos.x - min.x >= thickness
                && max.x - pos.x >= thickness
                && pos.y - min.y >= thickness
                && max.y - pos.y >= thickness
                && pos.z - min.z >= thickness
                && max.z - pos.z >= thickness;
            if interior {
                let Some(before) = world.stored_block(pos) else {
                    continue;
                };
                changes.push(BlockChange {
                    pos,
                    before: Some(before),
                    after: Some(StoredBlock {
                        state: "minecraft:air".to_owned(),
                        nbt: None,
                    }),
                });
            } else if let Some(pattern) = pattern {
                let Some(before) = world.stored_block(pos) else {
                    continue;
                };
                let Some(state) = pick_state(pattern, pos) else {
                    continue;
                };
                changes.push(BlockChange {
                    pos,
                    before: Some(before),
                    after: Some(StoredBlock {
                        state: state.canonical(),
                        nbt: None,
                    }),
                });
            }
        }
        make_job(label, world.world_id(), changes)
    }

    /// Place `pattern` on the first air block above the top solid block of every column.
    pub fn overlay(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        pattern: &BlockPattern,
        label: &str,
    ) -> Result<EditJob> {
        self.check_volume(selection)?;
        ensure_world(world, selection)?;
        ensure_pattern(pattern)?;
        let chunks = chunks_of(selection);
        let Some(missing) = request_chunks(world, &chunks)? else {
            return Ok(self.build_overlay(world, selection, pattern, label));
        };
        let engine = self.clone();
        let selection = selection.clone();
        let pattern = pattern.clone();
        let build_label = label.to_owned();
        Ok(pending_job(
            label,
            world.world_id(),
            chunks,
            missing,
            move |world| Ok(engine.build_overlay(world, &selection, &pattern, &build_label)),
        ))
    }

    fn build_overlay(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        pattern: &BlockPattern,
        label: &str,
    ) -> EditJob {
        let (min, max) = (selection.min(), selection.max());
        let mut changes = Vec::new();
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let mut surface = None;
                for y in (min.y..=max.y).rev() {
                    let pos = IVec3::new(x, y, z);
                    let Some(before) = world.stored_block(pos) else {
                        continue;
                    };
                    let Ok(parsed) = parse_block_state(&before.state) else {
                        continue;
                    };
                    if !parsed.is_air() {
                        surface = Some(y);
                        break;
                    }
                }
                let Some(surface) = surface else {
                    continue;
                };
                let target_y = surface + 1;
                if target_y > max.y {
                    continue;
                }
                let target = IVec3::new(x, target_y, z);
                let Some(before) = world.stored_block(target) else {
                    continue;
                };
                let Some(state) = pick_state(pattern, target) else {
                    continue;
                };
                changes.push(BlockChange {
                    pos: target,
                    before: Some(before),
                    after: Some(StoredBlock {
                        state: state.canonical(),
                        nbt: None,
                    }),
                });
            }
        }
        make_job(label, world.world_id(), changes)
    }

    /// Copy `selection` with an explicit paste anchor.
    ///
    /// The clipboard's `origin` is `placement`; `source_min` keeps the world
    /// minimum of the copied region so the cell that was at `source_min` pastes
    /// back at `placement`.
    pub fn copy_with_origin(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        placement: IVec3,
    ) -> Result<Clipboard> {
        ensure_world(world, selection)?;
        if let Some(missing) = self.selection_ready(world, selection)? {
            // A copy cannot wait across ticks, so it reports the missing chunks
            // instead of silently copying them as air.
            return Err(WorldEditError::ChunkPending(missing));
        }
        let min = selection.min();
        let size = selection.size();
        let mut block = ModularBlock::new("clipboard", size);

        for pos in selection.iter() {
            let state = world
                .block_state(pos)
                .unwrap_or_else(|| "minecraft:air".to_owned());
            let canonical = parse_block_state(&state)
                .map(|parsed| parsed.canonical())
                .unwrap_or(state);
            block.set_state(pos - min, &canonical)?;
        }

        for pos in selection.iter() {
            if let Some(nbt) = world.block_nbt(pos) {
                block.set_block_entity(pos - min, nbt);
            }
        }

        block.tags.insert(
            "worldedit.origin".to_owned(),
            format!("{},{},{}", placement.x, placement.y, placement.z),
        );
        block.tags.insert(
            "worldedit.source_min".to_owned(),
            format!("{},{},{}", min.x, min.y, min.z),
        );
        block
            .tags
            .insert("worldedit.world".to_owned(), world.world_id().to_owned());

        Ok(Clipboard {
            block,
            origin: placement,
            source_min: min,
            world_id: world.world_id().to_owned(),
            selection: Some(selection.clone()),
            transform: StateTransform::default(),
        })
    }

    pub fn copy(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
    ) -> Result<Clipboard> {
        self.copy_with_origin(world, selection, selection.min())
    }

    pub fn cut(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        label: &str,
    ) -> Result<(EditJob, Clipboard)> {
        let clipboard = self.copy(world, selection)?;
        let air = BlockPattern {
            entries: vec![crate::types::WeightedState {
                state: ParsedState::new("minecraft:air"),
                weight: 1,
            }],
        };
        let job = self.set(world, selection, &air, label)?;
        Ok((job, clipboard))
    }

    /// Paste `clipboard` and return the job plus an optional pasted selection.
    pub fn paste_with_selection(
        &self,
        world: &mut dyn WorldEditWorld,
        clipboard: &Clipboard,
        destination: IVec3,
        options: PasteOptions,
        label: &str,
    ) -> Result<(EditJob, Option<CuboidSelection>)> {
        let mut block = clipboard.block.clone();
        if !clipboard.transform.is_identity() {
            transform_module(&mut block, clipboard.transform)?;
        }

        let destination = if options.at_origin {
            clipboard.origin
        } else {
            destination
        };
        let offset = clipboard.placement_offset(destination);
        let bounds =
            CuboidSelection::new(world.world_id(), offset, offset + block.size - IVec3::ONE);

        if options.preview {
            let targets = preview_targets(world, &block, offset, &options);
            let job = make_job(label, world.world_id(), Vec::new());
            let selection = bounds_selection(world.world_id(), targets.into_iter());
            return Ok((job, selection));
        }

        let chunks = chunks_of(&bounds);
        let Some(missing) = request_chunks(world, &chunks)? else {
            return self.build_paste(world, &block, offset, &options, label);
        };
        // The pasted selection is computed from the clipboard alone; a preview
        // of the cells is exact and needs no chunk reads.
        let selection = if options.select_after {
            let world_id = world.world_id().to_owned();
            let targets = preview_targets(world, &block, offset, &options);
            bounds_selection(&world_id, targets.into_iter())
        } else {
            None
        };
        let engine = self.clone();
        let block = block.clone();
        let options = options.clone();
        let build_label = label.to_owned();
        Ok((
            pending_job(label, world.world_id(), chunks, missing, move |world| {
                let (job, _) = engine.build_paste(world, &block, offset, &options, &build_label)?;
                Ok(job)
            }),
            selection,
        ))
    }

    fn build_paste(
        &self,
        world: &mut dyn WorldEditWorld,
        block: &ModularBlock,
        offset: IVec3,
        options: &PasteOptions,
        label: &str,
    ) -> Result<(EditJob, Option<CuboidSelection>)> {
        let (changes, _) = clipboard_changes(
            world,
            block,
            offset,
            options.ignore_air,
            options.skip_structure_void,
            options.source_mask.as_ref(),
        );
        let job = make_job(label, world.world_id(), changes);
        let selection = if options.select_after {
            bounds_selection(
                &job.history.world_id,
                job.history.changes.iter().map(|c| c.pos),
            )
        } else {
            None
        };
        Ok((job, selection))
    }

    pub fn paste(
        &self,
        world: &mut dyn WorldEditWorld,
        clipboard: &Clipboard,
        destination: IVec3,
        options: PasteOptions,
        label: &str,
    ) -> Result<EditJob> {
        Ok(self
            .paste_with_selection(world, clipboard, destination, options, label)?
            .0)
    }

    /// Repeat the copied selection `count` times along an axis direction.
    pub fn stack(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        count: i32,
        direction: IVec3,
        ignore_air: bool,
        label: &str,
    ) -> Result<(EditJob, CuboidSelection)> {
        self.check_volume(selection)?;
        ensure_world(world, selection)?;
        if direction.x.abs() + direction.y.abs() + direction.z.abs() != 1
            || direction.x.abs() > 1
            || direction.y.abs() > 1
            || direction.z.abs() > 1
        {
            return Err(WorldEditError::Parse(
                "stack direction must be a single axis".to_owned(),
            ));
        }
        if count <= 0 {
            return Ok((
                make_job(label, world.world_id(), Vec::new()),
                selection.clone(),
            ));
        }

        let step = selection.size().dot(direction.abs());
        let mut union_min = selection.min();
        let mut union_max = selection.max();
        for i in 1..=count {
            let destination = selection.min() + direction * (step * i);
            union_min = union_min.min(destination);
            union_max = union_max.max(destination + selection.size() - IVec3::ONE);
        }
        let union = CuboidSelection::new(selection.world_id.clone(), union_min, union_max);
        let chunks = chunks_of(&union);
        let Some(missing) = request_chunks(world, &chunks)? else {
            return Ok((
                self.build_stack(world, selection, count, direction, ignore_air, label)?,
                union,
            ));
        };
        let engine = self.clone();
        let selection = selection.clone();
        let build_label = label.to_owned();
        Ok((
            pending_job(label, world.world_id(), chunks, missing, move |world| {
                engine.build_stack(
                    world,
                    &selection,
                    count,
                    direction,
                    ignore_air,
                    &build_label,
                )
            }),
            union,
        ))
    }

    fn build_stack(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        count: i32,
        direction: IVec3,
        ignore_air: bool,
        label: &str,
    ) -> Result<EditJob> {
        let step = selection.size().dot(direction.abs());
        let clipboard = self.copy(world, selection)?;
        let mut changes = Vec::new();
        for i in 1..=count {
            let destination = selection.min() + direction * (step * i);
            let offset = clipboard.placement_offset(destination);
            let (mut copy_changes, _) =
                clipboard_changes(world, &clipboard.block, offset, ignore_air, true, None);
            changes.append(&mut copy_changes);
        }
        Ok(make_job(label, world.world_id(), changes))
    }

    /// Cut the selection and paste it at `offset`, all in one job.
    pub fn move_selection(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        offset: IVec3,
        leave: Option<&BlockPattern>,
        ignore_air: bool,
        label: &str,
    ) -> Result<(EditJob, CuboidSelection)> {
        self.check_volume(selection)?;
        ensure_world(world, selection)?;
        if let Some(pattern) = leave {
            ensure_pattern(pattern)?;
        }

        let destination = selection.min() + offset;
        let destination_bounds = CuboidSelection::new(
            world.world_id(),
            destination,
            destination + selection.size() - IVec3::ONE,
        );
        // Both the source and the destination have to be editable.
        let mut chunks = chunks_of(selection);
        chunks.extend(chunks_of(&destination_bounds));
        chunks.sort_unstable();
        chunks.dedup();
        let Some(missing) = request_chunks(world, &chunks)? else {
            return Ok((
                self.build_move(world, selection, offset, leave, ignore_air, label)?,
                CuboidSelection::new(
                    selection.world_id.clone(),
                    selection.pos1 + offset,
                    selection.pos2 + offset,
                ),
            ));
        };
        let shifted = CuboidSelection::new(
            selection.world_id.clone(),
            selection.pos1 + offset,
            selection.pos2 + offset,
        );
        let engine = self.clone();
        let selection = selection.clone();
        let leave = leave.cloned();
        let build_label = label.to_owned();
        Ok((
            pending_job(label, world.world_id(), chunks, missing, move |world| {
                engine.build_move(
                    world,
                    &selection,
                    offset,
                    leave.as_ref(),
                    ignore_air,
                    &build_label,
                )
            }),
            shifted,
        ))
    }

    fn build_move(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        offset: IVec3,
        leave: Option<&BlockPattern>,
        ignore_air: bool,
        label: &str,
    ) -> Result<EditJob> {
        let clipboard = self.copy(world, selection)?;
        let destination = selection.min() + offset;

        let mut changes = Vec::new();
        for pos in selection.iter() {
            let Some(before) = world.stored_block(pos) else {
                continue;
            };
            let after_state = match leave {
                Some(pattern) => pick_state(pattern, pos)
                    .map(|state| state.canonical())
                    .unwrap_or_else(|| "minecraft:air".to_owned()),
                None => "minecraft:air".to_owned(),
            };
            changes.push(BlockChange {
                pos,
                before: Some(before),
                after: Some(StoredBlock {
                    state: after_state,
                    nbt: None,
                }),
            });
        }

        let paste_offset = clipboard.placement_offset(destination);
        let (mut pasted, _) = clipboard_changes(
            world,
            &clipboard.block,
            paste_offset,
            ignore_air,
            true,
            None,
        );
        changes.append(&mut pasted);

        Ok(make_job(label, world.world_id(), changes))
    }

    /// Count the cells matching `mask` (or non-air when no mask is given).
    pub fn count(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        mask: Option<&BlockMask>,
    ) -> Result<u64> {
        ensure_world(world, selection)?;
        if let Some(missing) = self.selection_ready(world, selection)? {
            return Err(WorldEditError::ChunkPending(missing));
        }

        let mut total = 0;
        for pos in selection.iter() {
            let Some(block) = world.stored_block(pos) else {
                continue;
            };
            let Ok(parsed) = parse_block_state(&block.state) else {
                continue;
            };
            let matches = match mask {
                Some(mask) => mask_accepts(world, Some(mask), Some(&parsed), pos),
                None => !parsed.is_air(),
            };
            if matches {
                total += 1;
            }
        }
        Ok(total)
    }

    /// Count every parsed state in the selection, keyed by canonical form.
    pub fn distribution(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
    ) -> Result<BTreeMap<String, u64>> {
        ensure_world(world, selection)?;
        if let Some(missing) = self.selection_ready(world, selection)? {
            return Err(WorldEditError::ChunkPending(missing));
        }

        let mut counts = BTreeMap::new();
        for pos in selection.iter() {
            let Some(block) = world.stored_block(pos) else {
                continue;
            };
            let Ok(parsed) = parse_block_state(&block.state) else {
                continue;
            };
            *counts.entry(parsed.canonical()).or_insert(0u64) += 1;
        }
        Ok(counts)
    }

    /// Apply `pattern` to every coordinate accepted by `shape`.
    fn fill(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        pattern: &BlockPattern,
        label: &str,
        shape: FillShape,
    ) -> Result<EditJob> {
        self.check_volume(selection)?;
        ensure_world(world, selection)?;
        ensure_pattern(pattern)?;
        let chunks = chunks_of(selection);
        let Some(missing) = request_chunks(world, &chunks)? else {
            return Ok(self.build_fill(world, selection, pattern, label, shape));
        };
        let engine = self.clone();
        let selection = selection.clone();
        let pattern = pattern.clone();
        let build_label = label.to_owned();
        Ok(pending_job(
            label,
            world.world_id(),
            chunks,
            missing,
            move |world| Ok(engine.build_fill(world, &selection, &pattern, &build_label, shape)),
        ))
    }

    fn build_fill(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        pattern: &BlockPattern,
        label: &str,
        shape: FillShape,
    ) -> EditJob {
        let (min, max) = (selection.min(), selection.max());
        let accept = |pos: IVec3| match shape {
            FillShape::All => true,
            FillShape::Walls => {
                pos.x == min.x || pos.x == max.x || pos.z == min.z || pos.z == max.z
            }
            FillShape::Outline => {
                pos.x == min.x
                    || pos.x == max.x
                    || pos.y == min.y
                    || pos.y == max.y
                    || pos.z == min.z
                    || pos.z == max.z
            }
        };

        let mut changes = Vec::new();
        for pos in selection.iter() {
            if !accept(pos) {
                continue;
            }
            let Some(before) = world.stored_block(pos) else {
                continue;
            };
            let Some(state) = pick_state(pattern, pos) else {
                continue;
            };
            let after = StoredBlock {
                state: state.canonical(),
                nbt: None,
            };
            changes.push(BlockChange {
                pos,
                before: Some(before),
                after: Some(after),
            });
        }
        make_job(label, world.world_id(), changes)
    }

    /// Rotate the clipboard's stored structure around its origin and clear the
    /// pending transform, so [`Self::paste`] sees already-rotated data.
    pub fn rotate_clipboard3(&self, clipboard: &mut Clipboard, rotation: Rotation3) -> Result<()> {
        let pivot = clipboard.source_min - clipboard.origin;
        let new_pivot = crate::pattern::rotate_module_about(&mut clipboard.block, pivot, rotation)?;
        clipboard.source_min = clipboard.origin + new_pivot;
        clipboard.transform = StateTransform::default();
        Ok(())
    }

    pub fn rotate_clipboard(&self, clipboard: &mut Clipboard, rotation: Rotation) -> Result<()> {
        self.rotate_clipboard3(clipboard, Rotation3::y(rotation))
    }

    /// Mirror the clipboard's stored structure around its origin and clear the
    /// pending transform.
    pub fn flip_clipboard(&self, clipboard: &mut Clipboard, axis: FlipAxis) -> Result<()> {
        let pivot = clipboard.source_min - clipboard.origin;
        let new_pivot = crate::pattern::flip_module_about(&mut clipboard.block, pivot, axis)?;
        clipboard.source_min = clipboard.origin + new_pivot;
        clipboard.transform = StateTransform::default();
        Ok(())
    }

    /// Advance a job by up to `budget` blocks. Returns `true` when the job is
    /// finished (successfully or with [`EditJob::error`] set).
    ///
    /// A job whose chunks are still loading is not built and writes nothing:
    /// it stays in [`JobPhase::WaitingForChunks`] until the host reports
    /// readiness, a refusal or the [`Self::chunk_timeout_ticks`] deadline. A
    /// job recorded in another dimension is left untouched for the tick that
    /// has its level in place.
    pub fn advance(
        &self,
        world: &mut dyn WorldEditWorld,
        job: &mut EditJob,
        budget: usize,
    ) -> bool {
        if job.done {
            return true;
        }

        if job.history.world_id != world.world_id() {
            // World affinity: never advance a queued edit into another level.
            return false;
        }

        if !self.poll_chunks(world, job) {
            // Still waiting: nothing was built, so nothing can be written.
            return false;
        }

        let mut remaining = budget.max(1);
        while remaining > 0 {
            let Some(mut batch) = job.batches.pop_front() else {
                break;
            };
            let take = batch.changes.len().min(remaining);
            let processed: Vec<BlockChange> = batch.changes.drain(..take).collect();

            match world.write_batch(&processed) {
                Ok(written) => job.applied = job.applied.saturating_add(written),
                Err(error) => {
                    // Report the first failure instead of dropping the write
                    // silently. The partial edit has no history entry, so undo
                    // can never replay changes that were never applied.
                    job.error = Some(error);
                    job.done = true;
                    job.history.changes.clear();
                    job.batches.clear();
                    return true;
                }
            }
            remaining -= take;

            if !batch.changes.is_empty() {
                job.batches.push_front(batch);
            }
        }

        job.done = job.batches.is_empty();
        job.done
    }

    /// Poll [`WorldEditWorld::ensure_chunks`] for a waiting job.
    ///
    /// Returns `true` when the job has left the waiting phase (ready, failed or
    /// timed out) and building may continue; `false` while the chunks load.
    fn poll_chunks(&self, world: &mut dyn WorldEditWorld, job: &mut EditJob) -> bool {
        let phase = std::mem::replace(&mut job.phase, JobPhase::Ready);
        let JobPhase::WaitingForChunks {
            requested,
            mut missing,
            mut waited,
            build,
        } = phase
        else {
            job.phase = JobPhase::Ready;
            return true;
        };

        match world.ensure_chunks(&missing) {
            ChunkReadiness::Ready => {
                world.release_chunks(&requested);
                match build(world) {
                    Ok(built) => {
                        job.history = built.history;
                        job.batches = built.batches;
                        job.applied = built.applied;
                        job.done = built.done;
                        job.phase = JobPhase::Ready;
                        job.error = None;
                    }
                    Err(error) => {
                        job.error = Some(error);
                        job.done = true;
                        job.history.changes.clear();
                        job.phase = JobPhase::Ready;
                    }
                }
                true
            }
            ChunkReadiness::Pending(still) => {
                waited = waited.saturating_add(1);
                if waited >= self.chunk_timeout_ticks.max(1) {
                    world.release_chunks(&requested);
                    job.error = Some(WorldEditError::ChunkTimeout { chunks: still });
                    job.done = true;
                    job.history.changes.clear();
                    job.phase = JobPhase::Ready;
                    true
                } else {
                    missing = still;
                    job.phase = JobPhase::WaitingForChunks {
                        requested,
                        missing,
                        waited,
                        build,
                    };
                    false
                }
            }
            ChunkReadiness::Failed(failed) => {
                world.release_chunks(&requested);
                job.error = Some(WorldEditError::ChunkUnavailable(failed));
                job.done = true;
                job.history.changes.clear();
                job.phase = JobPhase::Ready;
                true
            }
        }
    }

    /// Run a job to completion on the current world.
    ///
    /// A job that has to wait for chunks cannot be finished inside one call
    /// (only the tick loop can wait), so the requests are released and a typed
    /// [`WorldEditError::ChunkPending`] is returned instead of silently skipping
    /// the edit. A failed write is returned as its error after the job stops.
    pub fn run(&self, world: &mut dyn WorldEditWorld, job: &mut EditJob) -> Result<()> {
        loop {
            if self.advance(world, job, self.budget_per_tick) {
                break;
            }
            if let JobPhase::WaitingForChunks {
                requested, missing, ..
            } = &job.phase
            {
                world.release_chunks(requested);
                return Err(WorldEditError::ChunkPending(missing.clone()));
            }
        }
        match &job.error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }
}

fn ensure_world(world: &dyn WorldEditWorld, selection: &CuboidSelection) -> Result<()> {
    if selection.world_id != world.world_id() {
        return Err(WorldEditError::Parse(format!(
            "selection belongs to {}",
            selection.world_id
        )));
    }
    Ok(())
}

fn ensure_pattern(pattern: &BlockPattern) -> Result<()> {
    if pattern.is_empty() || pattern.total_weight() == 0 {
        return Err(WorldEditError::Parse("empty block pattern".to_owned()));
    }
    Ok(())
}

fn hash_position(pos: IVec3, seed: u64) -> u64 {
    let mut hash = seed;
    for value in [pos.x as i64, pos.y as i64, pos.z as i64] {
        let mut mixed = (value as u64).wrapping_add(0x9E37_79B9_7F4A_7C15) ^ hash;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        hash ^= mixed ^ (mixed >> 31);
    }
    hash
}

fn pick_state(pattern: &BlockPattern, pos: IVec3) -> Option<&ParsedState> {
    pattern.pick_roll(hash_position(pos, PATTERN_SEED) as u32)
}

/// A deterministic `0..100` roll for chance masks.
fn position_roll(pos: IVec3) -> u8 {
    (hash_position(pos, PATTERN_SEED) % 100) as u8
}

fn set_nbt_position(nbt: &mut Nbt, pos: IVec3) {
    if let Nbt::Compound(compound) = nbt {
        compound.insert("x".into(), Nbt::Int(pos.x));
        compound.insert("y".into(), Nbt::Int(pos.y));
        compound.insert("z".into(), Nbt::Int(pos.z));
    }
}

fn is_structure_void(state: &ParsedState) -> bool {
    matches!(
        state.name.as_str(),
        "structure_void" | "minecraft:structure_void"
    )
}

/// Evaluate a source mask against `parsed`, or accept everything without a mask.
fn mask_accepts(
    world: &mut dyn WorldEditWorld,
    mask: Option<&BlockMask>,
    parsed: Option<&ParsedState>,
    pos: IVec3,
) -> bool {
    let Some(mask) = mask else {
        return true;
    };
    let Some(parsed) = parsed else {
        return false;
    };
    let context: &dyn MaskContext = &*world;
    mask.matches(parsed, context, position_roll(pos))
}

/// Build changes for every clipboard cell placed at `offset`.
///
/// Returns the changes and the target position of every cell that survived the
/// air/structure-void/mask filters (used for preview selections).
fn clipboard_changes(
    world: &mut dyn WorldEditWorld,
    block: &ModularBlock,
    offset: IVec3,
    ignore_air: bool,
    skip_structure_void: bool,
    source_mask: Option<&BlockMask>,
) -> (Vec<BlockChange>, Vec<IVec3>) {
    let mut changes = Vec::new();
    let mut targets = Vec::new();
    for (index, &palette_index) in block.blocks.iter().enumerate() {
        let Some(relative) = block.position_of(index) else {
            continue;
        };
        let state = block
            .palette
            .get(palette_index as usize)
            .map(String::as_str)
            .unwrap_or("minecraft:air");
        let parsed = parse_block_state(state).ok();
        if ignore_air && parsed.as_ref().is_some_and(ParsedState::is_air) {
            continue;
        }
        if skip_structure_void && parsed.as_ref().is_some_and(is_structure_void) {
            continue;
        }
        let target = offset + relative;
        if !mask_accepts(world, source_mask, parsed.as_ref(), target) {
            continue;
        }
        targets.push(target);

        let Some(before) = world.stored_block(target) else {
            continue;
        };
        let mut nbt = block.block_entity_at(relative).cloned();
        if let Some(nbt) = &mut nbt {
            set_nbt_position(nbt, target);
        }
        let state = parsed
            .as_ref()
            .map(|parsed| parsed.canonical())
            .unwrap_or_else(|| state.to_owned());
        changes.push(BlockChange {
            pos: target,
            before: Some(before),
            after: Some(StoredBlock { state, nbt }),
        });
    }
    (changes, targets)
}

/// An inclusive selection covering `positions`, or `None` when there are none.
fn bounds_selection(
    world_id: &str,
    positions: impl Iterator<Item = IVec3>,
) -> Option<CuboidSelection> {
    let mut positions = positions;
    let first = positions.next()?;
    let mut min = first;
    let mut max = first;
    for pos in positions {
        min = min.min(pos);
        max = max.max(pos);
    }
    Some(CuboidSelection::new(world_id.to_owned(), min, max))
}

/// Which cells of a selection a fill writes.
#[derive(Clone, Copy, Debug)]
enum FillShape {
    All,
    Walls,
    Outline,
}

/// Ask the host to make `chunks` editable.
///
/// `Ok(None)` means they are ready; `Ok(Some(missing))` means the host is
/// loading them and the caller must defer its build; `Err` is a permanent
/// refusal.
fn request_chunks(
    world: &mut dyn WorldEditWorld,
    chunks: &[(i32, i32)],
) -> Result<Option<Vec<(i32, i32)>>> {
    match world.ensure_chunks(chunks) {
        ChunkReadiness::Ready => Ok(None),
        ChunkReadiness::Pending(missing) => Ok(Some(missing)),
        ChunkReadiness::Failed(failed) => Err(WorldEditError::ChunkUnavailable(failed)),
    }
}

/// A job that has requested `requested` chunks and builds its changes with
/// `build` once the host reports them ready.
fn pending_job<F>(
    label: &str,
    world_id: &str,
    requested: Vec<(i32, i32)>,
    missing: Vec<(i32, i32)>,
    build: F,
) -> EditJob
where
    F: Fn(&mut dyn WorldEditWorld) -> Result<EditJob> + Send + Sync + 'static,
{
    EditJob {
        history: HistoryEntry {
            label: label.to_owned(),
            world_id: world_id.to_owned(),
            changes: Vec::new(),
        },
        applied: 0,
        batches: VecDeque::new(),
        done: false,
        phase: JobPhase::WaitingForChunks {
            requested,
            missing,
            waited: 0,
            build: Arc::new(build),
        },
        error: None,
    }
}

/// The clipboard cells a paste would target, without reading the world.
fn preview_targets(
    world: &mut dyn WorldEditWorld,
    block: &ModularBlock,
    offset: IVec3,
    options: &PasteOptions,
) -> Vec<IVec3> {
    let mut targets = Vec::new();
    for cell in 0..block.blocks.len() {
        let Some(relative) = block.position_of(cell) else {
            continue;
        };
        let palette_index = block.blocks[cell];
        let state = block
            .palette
            .get(palette_index as usize)
            .map(String::as_str)
            .unwrap_or("minecraft:air");
        let parsed = parse_block_state(state).ok();
        if options.ignore_air && parsed.as_ref().is_some_and(ParsedState::is_air) {
            continue;
        }
        if options.skip_structure_void && parsed.as_ref().is_some_and(is_structure_void) {
            continue;
        }
        if !mask_accepts(
            world,
            options.source_mask.as_ref(),
            parsed.as_ref(),
            offset + relative,
        ) {
            continue;
        }
        targets.push(offset + relative);
    }
    targets
}

/// Group changes by chunk in a deterministic order and drop no-op changes.
fn make_job(label: &str, world_id: &str, changes: Vec<BlockChange>) -> EditJob {
    let changes: Vec<BlockChange> = changes
        .into_iter()
        .filter(|change| change.before != change.after)
        .collect();

    let mut groups: BTreeMap<(i32, i32), Vec<BlockChange>> = BTreeMap::new();
    for change in &changes {
        groups
            .entry(chunk_of(change.pos))
            .or_default()
            .push(change.clone());
    }

    let mut batches = VecDeque::new();
    for (chunk, mut chunk_changes) in groups {
        chunk_changes.sort_by_key(|change| (change.pos.x, change.pos.y, change.pos.z));
        batches.push_back(ChunkBatch {
            chunk,
            changes: chunk_changes,
        });
    }

    let done = batches.is_empty();
    EditJob {
        history: HistoryEntry {
            label: label.to_owned(),
            world_id: world_id.to_owned(),
            changes,
        },
        applied: 0,
        batches,
        done,
        phase: JobPhase::Ready,
        error: None,
    }
}

/// Whether a history entry was recorded against the same world.
pub fn history_matches_world(entry: &HistoryEntry, world: &dyn WorldEditWorld) -> bool {
    entry.world_id == world.world_id()
}

/// Build (but do not run) the job that replays a history entry.
///
/// The `before` side is read fresh from the world so that replaying twice
/// composes correctly; the `after` side is the stored target for the direction.
/// A history entry recorded in another world yields an empty job.
pub fn build_history_changes(
    world: &mut dyn WorldEditWorld,
    entry: &HistoryEntry,
    direction: HistoryDirection,
) -> EditJob {
    if !history_matches_world(entry, world) {
        return make_job(&entry.label, &entry.world_id, Vec::new());
    }
    let mut changes = Vec::new();
    for change in &entry.changes {
        let Some(fresh) = world.stored_block(change.pos) else {
            continue;
        };
        let target = match direction {
            HistoryDirection::Undo => change.before.clone(),
            HistoryDirection::Redo => change.after.clone(),
        };
        changes.push(BlockChange {
            pos: change.pos,
            before: Some(fresh),
            after: target,
        });
    }
    make_job(&entry.label, &entry.world_id, changes)
}

/// Replay a history entry with an explicit per-call budget.
pub fn apply_history_entry(
    world: &mut dyn WorldEditWorld,
    entry: &HistoryEntry,
    direction: HistoryDirection,
    budget: usize,
) -> Result<usize> {
    let mut job = build_history_changes(world, entry, direction);
    let engine = EditEngine::new(budget);
    engine.run(world, &mut job)?;
    Ok(job.applied)
}
