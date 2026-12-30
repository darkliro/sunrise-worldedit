//! The boundary between the WorldEdit engine and a live server world.

use std::collections::HashMap;
use std::fmt;

use glam::{IVec3, Vec3};

use crate::error::{Result, WorldEditError};
use crate::model::snapshot::SnapshotStore;
use crate::types::{
    BiomeId, BlockChange, BlockMask, ButcherFlags, CuboidSelection, EntityId, EntitySnapshot,
    MaskContext, Nbt, PlayerPose, StoredBlock, WorldId,
};

/// What the host world can do beyond plain block reads/writes.
///
/// Commands check this instead of assuming a capability and silently dropping
/// work. The default is the block-only host used by tests and the studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub blocks: bool,
    pub entities: bool,
    pub biomes: bool,
    pub chunk_loading: bool,
    pub batched_writes: bool,
    pub snapshots: bool,
    pub cui: bool,
    pub scripting: bool,
}

impl PlatformCapabilities {
    pub const BLOCKS_ONLY: Self = Self {
        blocks: true,
        entities: false,
        biomes: false,
        chunk_loading: false,
        batched_writes: false,
        snapshots: false,
        cui: false,
        scripting: false,
    };

    pub const FULL: Self = Self {
        blocks: true,
        entities: true,
        biomes: true,
        chunk_loading: true,
        batched_writes: true,
        snapshots: true,
        cui: true,
        scripting: true,
    };

    pub fn require(self, capability: &str, available: bool) -> Result<()> {
        if available {
            Ok(())
        } else {
            Err(WorldEditError::CapabilityUnavailable(capability.to_owned()))
        }
    }
}

impl Default for PlatformCapabilities {
    fn default() -> Self {
        Self::BLOCKS_ONLY
    }
}

/// Whether a set of chunks can be edited now, must wait, or can never load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChunkReadiness {
    Ready,
    Pending(Vec<(i32, i32)>),
    Failed(Vec<((i32, i32), String)>),
}

impl ChunkReadiness {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Pending(_))
    }
}

/// A host-side protection/claim check applied before a block, entity or biome
/// mutation. WorldEdit delegates this to WorldGuard; Sunrise hosts may leave it
/// as the default (allow) or plug in a claim system.
pub trait ProtectionCheck: Send + Sync {
    fn can_edit(&self, _player: &str, _world: &str, _pos: IVec3) -> bool {
        true
    }

    fn can_edit_region(&self, player: &str, world: &str, min: IVec3, max: IVec3) -> bool {
        self.can_edit(player, world, min) && self.can_edit(player, world, max)
    }
}

/// The default protection check: allow every edit.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllowAllProtection;

impl ProtectionCheck for AllowAllProtection {}

/// A mutable view of the blocks of one level.
///
/// Implementations translate canonical state strings to and from the server's
/// numeric registry and keep block-entity NBT in sync. Reads take `&self` so an
/// edit job can snapshot a whole chunk while iterating.
pub trait WorldEditWorld: MaskContext {
    /// The dimension id (`minecraft:overworld`, `mymod:arena`).
    fn world_id(&self) -> &str;

    /// The canonical state at `pos`, or `None` when the chunk is not loaded.
    fn block_state(&self, pos: IVec3) -> Option<String>;

    /// The block-entity tag at `pos`, if any.
    fn block_nbt(&self, pos: IVec3) -> Option<Nbt>;

    /// Write a state and replace (or remove) its block entity.
    fn set_block(&mut self, pos: IVec3, state: &str, nbt: Option<&Nbt>) -> Result<()>;

    /// A single block changed: send a block update to nearby players.
    fn notify_block(&mut self, pos: IVec3) {
        let chunk = chunk_of(pos);
        self.notify_chunk(chunk, &[pos]);
    }

    /// A batch of blocks in one chunk changed: send section updates once.
    fn notify_chunk(&mut self, _chunk: (i32, i32), _positions: &[IVec3]) {}

    /// Whether a chunk is loaded and can be edited.
    fn is_chunk_loaded(&self, _chunk: (i32, i32)) -> bool {
        true
    }

    /// Ask the platform to load a chunk. `false` means it is unavailable now.
    ///
    /// The default only reports the current state; hosts with async streaming
    /// override this to request the chunk and report once it is ready.
    fn ensure_chunk_loaded(&mut self, chunk: (i32, i32)) -> bool {
        self.is_chunk_loaded(chunk)
    }

    /// The registry data version of this world, used by schematic exports.
    fn data_version(&self) -> i32 {
        0
    }

    /// What this host supports beyond the block methods.
    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities::BLOCKS_ONLY
    }

    /// Ensure every chunk is editable. The default reports readiness for hosts
    /// that cannot request loads; a host with `chunk_loading` overrides this to
    /// request missing chunks and return `Pending` until they arrive.
    fn ensure_chunks(&mut self, chunks: &[(i32, i32)]) -> ChunkReadiness {
        let missing: Vec<(i32, i32)> = chunks
            .iter()
            .copied()
            .filter(|&chunk| !self.is_chunk_loaded(chunk))
            .collect();
        if missing.is_empty() {
            return ChunkReadiness::Ready;
        }
        if self.capabilities().chunk_loading {
            ChunkReadiness::Pending(missing)
        } else {
            ChunkReadiness::Failed(
                missing
                    .into_iter()
                    .map(|chunk| (chunk, "chunk loading is not supported".to_owned()))
                    .collect(),
            )
        }
    }

    /// Release load requests a host is holding for `chunks`.
    ///
    /// [`Self::ensure_chunks`] may keep a ticket per pending chunk; the engine
    /// calls this once the job that asked for them is finished, failed or timed
    /// out, so a host with async streaming does not hold columns forever.
    fn release_chunks(&mut self, _chunks: &[(i32, i32)]) {}

    /// Write a group of changes and publish them to clients.
    ///
    /// Hosts with `batched_writes` override this to emit section updates; the
    /// default preserves block-by-block semantics. An implementation either
    /// writes every change (returning how many it wrote) or reports an error;
    /// it is responsible for the client update, so the engine does not call
    /// [`Self::notify_chunk`] around it a second time.
    fn write_batch(&mut self, changes: &[BlockChange]) -> Result<usize> {
        let mut notified: HashMap<(i32, i32), Vec<IVec3>> = HashMap::new();
        let mut written = 0;
        for change in changes {
            let (state, nbt) = match &change.after {
                Some(after) => (after.state.as_str(), after.nbt.as_ref()),
                None => ("minecraft:air", None),
            };
            self.set_block(change.pos, state, nbt)?;
            notified
                .entry(chunk_of(change.pos))
                .or_default()
                .push(change.pos);
            written += 1;
        }
        for (chunk, positions) in notified {
            self.notify_chunk(chunk, &positions);
        }
        Ok(written)
    }

    /// Every entity whose bounding box intersects `bounds`.
    fn entities_in(&mut self, _bounds: &CuboidSelection) -> Result<Vec<EntitySnapshot>> {
        Err(WorldEditError::CapabilityUnavailable("entities".to_owned()))
    }

    /// Remove an entity, returning `false` when it was already gone.
    fn remove_entity(&mut self, _id: EntityId) -> Result<bool> {
        Err(WorldEditError::CapabilityUnavailable("entities".to_owned()))
    }

    /// Spawn an entity from a snapshot, assigning a fresh server id.
    fn spawn_entity(&mut self, _snapshot: &EntitySnapshot) -> Result<EntityId> {
        Err(WorldEditError::CapabilityUnavailable("entities".to_owned()))
    }

    /// Delete one chunk's stored data. Returns the number of blocks removed.
    ///
    /// Hosts without a chunk-deletion API keep the default and report
    /// [`WorldEditError::CapabilityUnavailable`]; a live world regenerates the
    /// column after deleting it.
    fn delete_chunk(&mut self, _chunk: (i32, i32)) -> Result<usize> {
        Err(WorldEditError::CapabilityUnavailable(
            "chunk deletion".to_owned(),
        ))
    }

    /// The biome at a block position.
    fn biome_at(&self, _pos: IVec3) -> Option<BiomeId> {
        None
    }

    /// Set the biome at a block position; `true` when it changed.
    fn set_biome(&mut self, _pos: IVec3, _biome: &BiomeId) -> Result<bool> {
        Err(WorldEditError::CapabilityUnavailable("biomes".to_owned()))
    }

    /// The player's current pose, when the host knows it.
    fn player_pose(&self, _player: &str) -> Option<PlayerPose> {
        None
    }

    /// Teleport a player, used by navigation commands.
    fn teleport_player(&mut self, _player: &str, _pose: PlayerPose) -> Result<()> {
        Err(WorldEditError::CapabilityUnavailable(
            "player teleport".to_owned(),
        ))
    }

    /// Raycast along a player's look vector to the first matching block.
    fn raycast_target(
        &self,
        _player: &str,
        _max_distance: f32,
        _mask: Option<&BlockMask>,
    ) -> Result<Option<IVec3>> {
        Err(WorldEditError::CapabilityUnavailable(
            "raycast target".to_owned(),
        ))
    }

    /// Remove hostile or flagged entities near `origin` within `radius`.
    fn butcher_entities(
        &mut self,
        _origin: Vec3,
        _radius: Option<f32>,
        _flags: &ButcherFlags,
    ) -> Result<usize> {
        Err(WorldEditError::CapabilityUnavailable(
            "butcher entities".to_owned(),
        ))
    }

    /// Remove entities matching `entity_type` near `origin` within `radius`.
    fn remove_entities(
        &mut self,
        _origin: Vec3,
        _radius: Option<f32>,
        _entity_type: &str,
    ) -> Result<usize> {
        Err(WorldEditError::CapabilityUnavailable(
            "remove entities".to_owned(),
        ))
    }

    /// Persistent snapshot store backing `/snapshot` and `/restore`, if configured.
    fn snapshot_store(&self) -> Option<&SnapshotStore> {
        None
    }

    /// Mutable access to the persistent snapshot store, if configured.
    fn snapshot_store_mut(&mut self) -> Option<&mut SnapshotStore> {
        None
    }

    /// The host's claim/protection check, if any.
    fn protection(&self) -> Option<&dyn ProtectionCheck> {
        None
    }

    /// Whether `player` may edit `pos` under the host protection check.
    fn can_edit(&self, player: &str, pos: IVec3) -> bool {
        self.protection()
            .is_none_or(|protection| protection.can_edit(player, self.world_id(), pos))
    }

    /// Whether `player` may edit every block in the inclusive box.
    fn can_edit_region(&self, player: &str, min: IVec3, max: IVec3) -> bool {
        self.protection()
            .is_none_or(|protection| protection.can_edit_region(player, self.world_id(), min, max))
    }

    /// Read a block and its NBT together.
    fn stored_block(&self, pos: IVec3) -> Option<StoredBlock> {
        Some(StoredBlock {
            state: self.block_state(pos)?,
            nbt: self.block_nbt(pos),
        })
    }
}

/// Every chunk touched by a selection, in deterministic order.
pub fn chunks_of(selection: &CuboidSelection) -> Vec<(i32, i32)> {
    let (min, max) = (selection.min(), selection.max());
    let mut chunks = Vec::new();
    for cx in min.x.div_euclid(16)..=max.x.div_euclid(16) {
        for cz in min.z.div_euclid(16)..=max.z.div_euclid(16) {
            chunks.push((cx, cz));
        }
    }
    chunks
}

pub fn chunk_of(pos: IVec3) -> (i32, i32) {
    (pos.x.div_euclid(16), pos.z.div_euclid(16))
}

/// A sink for selection particles. The server adapter sends vanilla packets.
pub trait ParticleSink {
    /// Draw one particle of `kind` (for example `minecraft:end_rod`) at `pos`.
    fn particle(&mut self, kind: &str, pos: Vec3);
}

/// A permission check (`sunrise.worldedit.*`).
pub trait PermissionCheck {
    fn allowed(&self, player: &str, node: &str) -> bool;
}

/// An implementation that allows every node, for single-player and tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllowAll;

impl PermissionCheck for AllowAll {
    fn allowed(&self, _player: &str, _node: &str) -> bool {
        true
    }
}

/// A sink for command feedback.
pub trait MessageSink {
    fn send(&mut self, message: &str);
}

impl MessageSink for Vec<String> {
    fn send(&mut self, message: &str) {
        self.push(message.to_owned());
    }
}

/// An in-memory world used by the studio, tests and standalone tooling.
#[derive(Clone, Debug)]
pub struct MemoryWorld {
    pub world_id: WorldId,
    blocks: HashMap<IVec3, StoredBlock>,
    entities: HashMap<EntityId, EntitySnapshot>,
    biomes: HashMap<IVec3, BiomeId>,
    player_poses: HashMap<String, PlayerPose>,
    next_entity_id: u64,
    pub notified: Vec<IVec3>,
    pub chunk_notifications: Vec<(i32, i32)>,
    protection: ProtectionHandle,
}

#[derive(Clone, Default)]
struct ProtectionHandle(Option<std::sync::Arc<dyn ProtectionCheck>>);

impl fmt::Debug for ProtectionHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() {
            "ProtectionHandle(installed)"
        } else {
            "ProtectionHandle(none)"
        })
    }
}

impl MemoryWorld {
    pub fn new(world_id: impl Into<WorldId>) -> Self {
        Self {
            world_id: world_id.into(),
            blocks: HashMap::new(),
            entities: HashMap::new(),
            biomes: HashMap::new(),
            player_poses: HashMap::new(),
            next_entity_id: 1,
            notified: Vec::new(),
            chunk_notifications: Vec::new(),
            protection: ProtectionHandle::default(),
        }
    }

    /// Install a protection check on this in-memory world.
    pub fn set_protection(&mut self, protection: Box<dyn ProtectionCheck>) {
        self.protection = ProtectionHandle(Some(std::sync::Arc::from(protection)));
    }

    /// Directly place a block without recording a notification.
    pub fn put(&mut self, pos: IVec3, state: &str) {
        self.blocks.insert(
            pos,
            StoredBlock {
                state: state.to_owned(),
                nbt: None,
            },
        );
    }

    pub fn put_with_nbt(&mut self, pos: IVec3, state: &str, nbt: Nbt) {
        self.blocks.insert(
            pos,
            StoredBlock {
                state: state.to_owned(),
                nbt: Some(nbt),
            },
        );
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Add an entity to the in-memory world, assigning an id when absent.
    pub fn put_entity(&mut self, mut snapshot: EntitySnapshot) -> EntityId {
        let id = snapshot.id.unwrap_or_else(|| {
            let id = EntityId(self.next_entity_id);
            self.next_entity_id += 1;
            id
        });
        snapshot.id = Some(id);
        self.entities.insert(id, snapshot);
        id
    }

    pub fn entities(&self) -> impl Iterator<Item = &EntitySnapshot> {
        self.entities.values()
    }

    /// Set a biome cell for tests and fixtures.
    pub fn put_biome(&mut self, pos: IVec3, biome: impl Into<String>) {
        self.biomes.insert(pos, BiomeId::new(biome));
    }

    /// Set a player's pose for navigation tests.
    pub fn set_player_pose(&mut self, player: &str, pose: PlayerPose) {
        self.player_poses.insert(player.to_owned(), pose);
    }

    pub fn clear_notifications(&mut self) {
        self.notified.clear();
        self.chunk_notifications.clear();
    }
}

impl MaskContext for MemoryWorld {}

impl WorldEditWorld for MemoryWorld {
    fn world_id(&self) -> &str {
        &self.world_id
    }

    fn protection(&self) -> Option<&dyn ProtectionCheck> {
        self.protection.0.as_deref()
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        self.blocks.get(&pos).map(|block| block.state.clone())
    }

    fn block_nbt(&self, pos: IVec3) -> Option<Nbt> {
        self.blocks.get(&pos).and_then(|block| block.nbt.clone())
    }

    fn set_block(&mut self, pos: IVec3, state: &str, nbt: Option<&Nbt>) -> Result<()> {
        if state.trim().is_empty() {
            return Err(WorldEditError::Parse("empty block state".to_owned()));
        }
        self.blocks.insert(
            pos,
            StoredBlock {
                state: state.to_owned(),
                nbt: nbt.cloned(),
            },
        );
        Ok(())
    }

    fn notify_block(&mut self, pos: IVec3) {
        self.notified.push(pos);
    }

    fn notify_chunk(&mut self, chunk: (i32, i32), positions: &[IVec3]) {
        self.chunk_notifications.push(chunk);
        self.notified.extend_from_slice(positions);
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            blocks: true,
            entities: true,
            biomes: true,
            chunk_loading: false,
            batched_writes: true,
            snapshots: false,
            cui: false,
            scripting: true,
        }
    }

    fn entities_in(&mut self, bounds: &CuboidSelection) -> Result<Vec<EntitySnapshot>> {
        let (min, max) = (bounds.min().as_vec3(), bounds.max().as_vec3() + Vec3::ONE);
        Ok(self
            .entities
            .values()
            .filter(|entity| {
                entity.pos.x >= min.x
                    && entity.pos.x <= max.x
                    && entity.pos.y >= min.y
                    && entity.pos.y <= max.y
                    && entity.pos.z >= min.z
                    && entity.pos.z <= max.z
            })
            .cloned()
            .collect())
    }

    fn remove_entity(&mut self, id: EntityId) -> Result<bool> {
        Ok(self.entities.remove(&id).is_some())
    }

    fn spawn_entity(&mut self, snapshot: &EntitySnapshot) -> Result<EntityId> {
        Ok(self.put_entity(snapshot.clone()))
    }

    fn delete_chunk(&mut self, chunk: (i32, i32)) -> Result<usize> {
        let mut removed = 0;
        self.blocks.retain(|pos, _| {
            if chunk_of(*pos) == chunk {
                removed += 1;
                false
            } else {
                true
            }
        });
        self.biomes.retain(|pos, _| chunk_of(*pos) != chunk);
        self.entities.retain(|_, entity| {
            let pos = entity.pos.floor().as_ivec3();
            chunk_of(pos) != chunk
        });
        Ok(removed)
    }

    fn biome_at(&self, pos: IVec3) -> Option<BiomeId> {
        self.biomes.get(&pos).cloned()
    }

    fn set_biome(&mut self, pos: IVec3, biome: &BiomeId) -> Result<bool> {
        Ok(self.biomes.insert(pos, biome.clone()) != Some(biome.clone()))
    }

    fn player_pose(&self, player: &str) -> Option<PlayerPose> {
        self.player_poses.get(player).copied()
    }

    fn teleport_player(&mut self, player: &str, pose: PlayerPose) -> Result<()> {
        self.player_poses.insert(player.to_owned(), pose);
        Ok(())
    }
}
