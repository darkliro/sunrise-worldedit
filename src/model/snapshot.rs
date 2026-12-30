//! Persistent snapshots used by WorldEdit's `/snapshot` and `/restore`.
//!
//! A snapshot stores the canonical block states (and block-entity NBT) of a
//! selection in a chunk-grouped, palette-deduplicated payload. Payloads are
//! postcard-encoded, gzip-compressed and written atomically beside a readable
//! TOML index. The index is the source of truth for ids, names, slots and
//! retention order; data files are named after the numeric id alone.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use glam::IVec3;
use serde::{Deserialize, Serialize};
use sunrise_core::nbt::{JavaString, Limits, NamedTag, read_named, write_named};

use crate::error::{Result, WorldEditError};
use crate::storage::{atomic_write, confined_read_path, confined_write_path};
use crate::types::{BlockChange, CuboidSelection, Nbt, SelectionShape, StoredBlock, WorldId};
use crate::world::{ChunkReadiness, WorldEditWorld, chunk_of, chunks_of};

/// Magic bytes at the start of every snapshot data file.
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"SWES";

/// On-disk snapshot payload version.
pub const SNAPSHOT_FORMAT_VERSION: u32 = 1;

/// Name of the index file inside a [`SnapshotStore`] root.
pub const INDEX_FILE: &str = "index.toml";

const INDEX_VERSION: u32 = 1;
const MAX_DECOMPRESSED_BYTES: u64 = 1 << 30;
/// `u16` palette indices address 65_536 distinct states.
const MAX_PALETTE_ENTRIES: usize = u16::MAX as usize + 1;

/// A stable snapshot identifier, also the file stem of its data file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SnapshotId(pub u64);

impl SnapshotId {
    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Which WorldEdit snapshot slot an image belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnapshotSlot {
    /// `/snapshot before <name>`.
    #[default]
    Before,
    /// `/snapshot after <name>`.
    After,
    /// An image addressed directly by id (`/snapshot use <id>`).
    Explicit(SnapshotId),
}

impl SnapshotSlot {
    pub fn explicit(id: SnapshotId) -> Self {
        Self::Explicit(id)
    }

    /// The id this slot resolves to when it already names one.
    pub fn resolved(self) -> Option<SnapshotId> {
        match self {
            Self::Explicit(id) => Some(id),
            Self::Before | Self::After => None,
        }
    }
}

impl fmt::Display for SnapshotSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Before => f.write_str("before"),
            Self::After => f.write_str("after"),
            Self::Explicit(id) => write!(f, "snapshot {id}"),
        }
    }
}

/// Metadata for one stored snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotMeta {
    pub id: SnapshotId,
    pub name: String,
    pub world_id: WorldId,
    /// Game tick supplied by the host clock; `0` when the store has no tick.
    pub created_tick: u64,
    /// Unix timestamp in seconds.
    pub created_time: u64,
    /// Inclusive lower corner of the captured region.
    pub min: IVec3,
    /// Inclusive upper corner of the captured region.
    pub max: IVec3,
    /// Number of block cells recorded (including air).
    pub block_count: u64,
    /// Size of the compressed `.snapshot` file in bytes.
    pub compressed_size: u64,
    #[serde(default)]
    pub slot: SnapshotSlot,
}

impl SnapshotMeta {
    pub fn size(&self) -> IVec3 {
        (self.max - self.min + IVec3::ONE).max(IVec3::ONE)
    }

    pub fn volume(&self) -> u64 {
        let size = self.size();
        size.x as u64 * size.y as u64 * size.z as u64
    }
}

/// A capture timestamp. Hosts with a running server override [`SnapshotClock`]
/// so snapshots carry the game tick as well as wall time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotTime {
    pub tick: u64,
    pub time: u64,
}

/// Supplies capture timestamps. Tests use a fixed implementation.
pub trait SnapshotClock: Send + Sync {
    fn now(&self) -> SnapshotTime;
}

/// Wall-clock timestamps; the game tick is left at zero.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemSnapshotClock;

impl SnapshotClock for SystemSnapshotClock {
    fn now(&self) -> SnapshotTime {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        SnapshotTime { tick: 0, time }
    }
}

/// A fully decoded snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub meta: SnapshotMeta,
    pub shape: SelectionShape,
    /// Canonical block states, indexed by the palette ids in `blocks`.
    pub palette: Vec<String>,
    /// Recorded cells in deterministic capture order.
    pub blocks: Vec<(IVec3, u16)>,
    /// Block-entity NBT keyed by block position.
    pub block_entities: Vec<(IVec3, Nbt)>,
}

impl Snapshot {
    /// The canonical state recorded at `pos`, if this snapshot contains it.
    pub fn state_at(&self, pos: IVec3) -> Option<&str> {
        self.blocks
            .iter()
            .find(|(candidate, _)| *candidate == pos)
            .and_then(|(_, index)| self.palette.get(usize::from(*index)))
            .map(String::as_str)
    }

    /// The recorded block plus its NBT at `pos`.
    pub fn stored_block_at(&self, pos: IVec3) -> Option<StoredBlock> {
        let index = self
            .blocks
            .iter()
            .find(|(candidate, _)| *candidate == pos)
            .map(|(_, index)| *index)?;
        Some(StoredBlock {
            state: self.palette.get(usize::from(index))?.clone(),
            nbt: block_entity_at(&self.block_entities, pos),
        })
    }
}

/// A before/after image pair sharing one snapshot name.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotPair {
    pub before: SnapshotMeta,
    pub after: SnapshotMeta,
}

/// Persistent snapshot store rooted at a directory.
pub struct SnapshotStore {
    root: PathBuf,
    clock: Box<dyn SnapshotClock>,
}

impl SnapshotStore {
    /// Create a store using wall-clock capture timestamps.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_clock(root, SystemSnapshotClock)
    }

    /// Create a store with an explicit clock (used by tests and server hosts).
    pub fn with_clock(root: impl Into<PathBuf>, clock: impl SnapshotClock + 'static) -> Self {
        Self {
            root: root.into(),
            clock: Box::new(clock),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Path of the readable snapshot index.
    pub fn index_path(&self) -> PathBuf {
        self.root.join(INDEX_FILE)
    }

    /// Path of the compressed payload for `id`.
    pub fn snapshot_path(&self, id: SnapshotId) -> PathBuf {
        self.root.join(format!("{}.snapshot", id.0))
    }

    /// Capture a `/snapshot before` image.
    pub fn capture(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        name: &str,
    ) -> Result<SnapshotMeta> {
        self.capture_slot(world, selection, name, SnapshotSlot::Before)
    }

    /// Capture into an explicit slot. Explicit ids cannot be captured into.
    pub fn capture_slot(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        name: &str,
        slot: SnapshotSlot,
    ) -> Result<SnapshotMeta> {
        self.capture_with_limit(world, selection, name, slot, 0)
    }

    /// Capture and immediately apply `snapshot_limit` retention.
    ///
    /// A limit of `0` keeps every snapshot. Otherwise the oldest snapshots
    /// (lowest ids) beyond the limit are deleted.
    pub fn capture_with_limit(
        &self,
        world: &mut dyn WorldEditWorld,
        selection: &CuboidSelection,
        name: &str,
        slot: SnapshotSlot,
        snapshot_limit: usize,
    ) -> Result<SnapshotMeta> {
        if slot.resolved().is_some() {
            return Err(WorldEditError::Parse(
                "cannot capture into an explicit snapshot id".to_owned(),
            ));
        }
        validate_name(name)?;
        let world_id = world.world_id().to_owned();
        if !selection.world_id.is_empty() && selection.world_id != world_id {
            return Err(WorldEditError::Parse(format!(
                "selection belongs to world `{}`, not `{world_id}`",
                selection.world_id
            )));
        }

        let min = selection.min();
        let max = selection.max();
        let size = (max - min + IVec3::ONE).max(IVec3::ONE);
        if size.x <= 0 || size.y <= 0 || size.z <= 0 {
            return Err(WorldEditError::InvalidSize(size));
        }
        let width = u32::try_from(size.x).map_err(|_| WorldEditError::InvalidSize(size))?;
        let depth = u32::try_from(size.z).map_err(|_| WorldEditError::InvalidSize(size))?;

        let chunks = chunks_of(selection);
        ensure_ready(world, &chunks)?;

        let mut palette = Vec::new();
        let mut palette_ids: HashMap<String, u16> = HashMap::new();
        let mut chunk_builders: BTreeMap<(i32, i32), ChunkPayload> = BTreeMap::new();
        let mut block_count = 0u64;

        for pos in selection.iter() {
            let relative_x =
                u32::try_from(pos.x - min.x).map_err(|_| WorldEditError::InvalidSize(size))?;
            let relative_y =
                u32::try_from(pos.y - min.y).map_err(|_| WorldEditError::InvalidSize(size))?;
            let relative_z =
                u32::try_from(pos.z - min.z).map_err(|_| WorldEditError::InvalidSize(size))?;
            let offset = relative_y
                .checked_mul(depth)
                .and_then(|value| value.checked_add(relative_z))
                .and_then(|value| value.checked_mul(width))
                .and_then(|value| value.checked_add(relative_x))
                .ok_or(WorldEditError::InvalidSize(size))?;

            let stored = world.stored_block(pos).unwrap_or(StoredBlock {
                state: "minecraft:air".to_owned(),
                nbt: None,
            });
            let palette_index = match palette_ids.get(&stored.state) {
                Some(index) => *index,
                None => {
                    if palette.len() >= MAX_PALETTE_ENTRIES {
                        return Err(WorldEditError::PaletteFull);
                    }
                    let index = palette.len() as u16;
                    palette.push(stored.state.clone());
                    palette_ids.insert(stored.state.clone(), index);
                    index
                }
            };

            let chunk = chunk_of(pos);
            let entry = chunk_builders.entry(chunk).or_insert_with(|| ChunkPayload {
                cx: chunk.0,
                cz: chunk.1,
                offsets: Vec::new(),
                blocks: Vec::new(),
                block_entities: Vec::new(),
            });
            entry.offsets.push(offset);
            entry.blocks.push(palette_index);
            if let Some(nbt) = stored.nbt {
                entry.block_entities.push(EntityPayload {
                    offset,
                    nbt: encode_nbt(&nbt)?,
                });
            }
            block_count += 1;
        }

        let payload = SnapshotPayload {
            world_id: world_id.clone(),
            min: [min.x, min.y, min.z],
            max: [max.x, max.y, max.z],
            shape: selection.shape,
            palette,
            chunks: chunk_builders.into_values().collect(),
        };
        let bytes = encode_payload(&payload)?;

        let mut index = self.read_index()?;
        let id = SnapshotId(
            index
                .snapshots
                .iter()
                .map(|meta| meta.id.0)
                .max()
                .unwrap_or(0)
                + 1,
        );
        let now = self.clock.now();
        let meta = SnapshotMeta {
            id,
            name: name.to_owned(),
            world_id,
            created_tick: now.tick,
            created_time: now.time,
            min,
            max,
            block_count,
            compressed_size: bytes.len() as u64,
            slot,
        };

        let path = confined_write_path(&self.root, &PathBuf::from(format!("{}.snapshot", id.0)))
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
        atomic_write(&path, &bytes)?;

        index.snapshots.push(meta.clone());
        index.snapshots.sort_by_key(|snapshot| snapshot.id);
        self.write_index(&index)?;
        if snapshot_limit > 0 {
            self.prune(snapshot_limit)?;
        }
        Ok(meta)
    }

    /// Metadata of every snapshot, ordered by id.
    pub fn list(&self) -> Result<Vec<SnapshotMeta>> {
        let mut index = self.read_index()?;
        index.snapshots.sort_by_key(|snapshot| snapshot.id);
        Ok(index.snapshots)
    }

    /// Load and decode one snapshot.
    pub fn load(&self, id: SnapshotId) -> Result<Snapshot> {
        let index = self.read_index()?;
        let meta = index
            .snapshots
            .iter()
            .find(|snapshot| snapshot.id == id)
            .cloned()
            .ok_or_else(|| WorldEditError::NotFound(format!("snapshot {id}")))?;
        let path = confined_read_path(&self.root, &PathBuf::from(format!("{}.snapshot", id.0)))
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
        let bytes = fs::read(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                WorldEditError::NotFound(format!("snapshot {id}"))
            } else {
                WorldEditError::Io(error.to_string())
            }
        })?;
        decode_payload(&bytes, &meta)
    }

    /// Delete a snapshot and its payload file.
    pub fn delete(&self, id: SnapshotId) -> Result<()> {
        let mut index = self.read_index()?;
        let position = index
            .snapshots
            .iter()
            .position(|snapshot| snapshot.id == id)
            .ok_or_else(|| WorldEditError::NotFound(format!("snapshot {id}")))?;
        index.snapshots.remove(position);
        self.write_index(&index)?;
        match fs::remove_file(self.snapshot_path(id)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Rename a snapshot without touching its payload.
    pub fn rename(&self, id: SnapshotId, name: &str) -> Result<SnapshotMeta> {
        validate_name(name)?;
        let mut index = self.read_index()?;
        let meta = index
            .snapshots
            .iter_mut()
            .find(|snapshot| snapshot.id == id)
            .ok_or_else(|| WorldEditError::NotFound(format!("snapshot {id}")))?;
        meta.name = name.to_owned();
        let meta = meta.clone();
        self.write_index(&index)?;
        Ok(meta)
    }

    /// Delete the oldest snapshots so only `snapshot_limit` remain.
    ///
    /// `0` disables retention. Returns the deleted ids in deletion order.
    pub fn prune(&self, snapshot_limit: usize) -> Result<Vec<SnapshotId>> {
        if snapshot_limit == 0 {
            return Ok(Vec::new());
        }
        let mut index = self.read_index()?;
        index.snapshots.sort_by_key(|snapshot| snapshot.id);
        if index.snapshots.len() <= snapshot_limit {
            return Ok(Vec::new());
        }
        let remove_count = index.snapshots.len() - snapshot_limit;
        let removed: Vec<SnapshotMeta> = index.snapshots.drain(..remove_count).collect();
        let ids = removed.iter().map(|meta| meta.id).collect::<Vec<_>>();
        self.write_index(&index)?;
        for meta in removed {
            match fs::remove_file(self.snapshot_path(meta.id)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(ids)
    }

    /// The newest image in `slot`, or the explicit image for [`SnapshotSlot::Explicit`].
    pub fn latest(&self, slot: SnapshotSlot) -> Result<Option<SnapshotMeta>> {
        let snapshots = self.list()?;
        Ok(match slot {
            SnapshotSlot::Explicit(id) => snapshots.into_iter().find(|snapshot| snapshot.id == id),
            SnapshotSlot::Before | SnapshotSlot::After => snapshots
                .into_iter()
                .filter(|snapshot| snapshot.slot == slot)
                .max_by_key(|snapshot| snapshot.id),
        })
    }

    /// Resolve a slot to a concrete id, or report that the slot is empty.
    pub fn resolve_slot(&self, slot: SnapshotSlot) -> Result<SnapshotId> {
        if let Some(id) = slot.resolved() {
            if self.list()?.iter().any(|snapshot| snapshot.id == id) {
                return Ok(id);
            }
            return Err(WorldEditError::NotFound(format!("snapshot {id}")));
        }
        self.latest(slot)?
            .map(|snapshot| snapshot.id)
            .ok_or_else(|| WorldEditError::NotFound(format!("snapshot slot {slot}")))
    }

    /// Find the newest before/after image pair with `name` in one world.
    pub fn pair(&self, name: &str) -> Result<Option<SnapshotPair>> {
        let snapshots = self.list()?;
        let before = snapshots
            .iter()
            .filter(|snapshot| snapshot.name == name && snapshot.slot == SnapshotSlot::Before)
            .max_by_key(|snapshot| snapshot.id);
        let after = snapshots
            .iter()
            .filter(|snapshot| snapshot.name == name && snapshot.slot == SnapshotSlot::After)
            .max_by_key(|snapshot| snapshot.id);
        match (before, after) {
            (Some(before), Some(after)) if before.world_id == after.world_id => {
                Ok(Some(SnapshotPair {
                    before: before.clone(),
                    after: after.clone(),
                }))
            }
            _ => Ok(None),
        }
    }

    /// Restore a snapshot at its original coordinates.
    ///
    /// A supplied selection filters the restored cells to those it contains;
    /// it must belong to the snapshot's world.
    pub fn restore(
        &self,
        world: &mut dyn WorldEditWorld,
        id: SnapshotId,
        selection: Option<&CuboidSelection>,
    ) -> Result<Vec<BlockChange>> {
        self.restore_as(world, id, selection, "")
    }

    /// Restore with an explicit player name for the protection check.
    pub fn restore_as(
        &self,
        world: &mut dyn WorldEditWorld,
        id: SnapshotId,
        selection: Option<&CuboidSelection>,
        player: &str,
    ) -> Result<Vec<BlockChange>> {
        let snapshot = self.load(id)?;
        let world_id = world.world_id().to_owned();
        if snapshot.meta.world_id != world_id {
            return Err(WorldEditError::Parse(format!(
                "snapshot {id} belongs to world `{}`, not `{world_id}`",
                snapshot.meta.world_id
            )));
        }
        if let Some(selection) = selection
            && !selection.world_id.is_empty()
            && selection.world_id != snapshot.meta.world_id
        {
            return Err(WorldEditError::Parse(format!(
                "selection belongs to world `{}`, not `{}`",
                selection.world_id, snapshot.meta.world_id
            )));
        }

        let cells = snapshot
            .blocks
            .iter()
            .copied()
            .filter(|(pos, _)| selection.is_none_or(|selection| selection.contains(*pos)))
            .collect::<Vec<_>>();

        let mut chunk_set = BTreeSet::new();
        for (pos, _) in &cells {
            chunk_set.insert(chunk_of(*pos));
        }
        let chunks = chunk_set.into_iter().collect::<Vec<_>>();
        ensure_ready(world, &chunks)?;

        if !cells.is_empty()
            && let Some(protection) = world.protection()
        {
            let (min, max) = match selection {
                Some(selection) => (selection.min(), selection.max()),
                None => (snapshot.meta.min, snapshot.meta.max),
            };
            if !protection.can_edit_region(player, &world_id, min, max) {
                return Err(WorldEditError::PermissionDenied(
                    "sunrise.worldedit.snapshot.restore".to_owned(),
                ));
            }
        }

        let mut changes = Vec::new();
        for (pos, palette_index) in cells {
            let state = snapshot
                .palette
                .get(usize::from(palette_index))
                .ok_or(WorldEditError::InvalidPaletteIndex(palette_index))?
                .clone();
            let after = StoredBlock {
                state,
                nbt: block_entity_at(&snapshot.block_entities, pos),
            };
            let before = world.stored_block(pos);
            if same_block(before.as_ref(), &after) {
                continue;
            }
            changes.push(BlockChange {
                pos,
                before,
                after: Some(after),
            });
        }
        if !changes.is_empty() {
            world.write_batch(&changes)?;
        }
        Ok(changes)
    }

    /// Restore the newest image in a slot.
    pub fn restore_slot(
        &self,
        world: &mut dyn WorldEditWorld,
        slot: SnapshotSlot,
        selection: Option<&CuboidSelection>,
    ) -> Result<Vec<BlockChange>> {
        let id = self.resolve_slot(slot)?;
        self.restore(world, id, selection)
    }

    /// Diff two snapshots into history-compatible changes, ordered by position.
    pub fn diff(&self, before_id: SnapshotId, after_id: SnapshotId) -> Result<Vec<BlockChange>> {
        let before = self.load(before_id)?;
        let after = self.load(after_id)?;
        if before.meta.world_id != after.meta.world_id {
            return Err(WorldEditError::Parse(format!(
                "cannot diff snapshots from `{}` and `{}`",
                before.meta.world_id, after.meta.world_id
            )));
        }
        let before_blocks = normalized_blocks(&before);
        let after_blocks = normalized_blocks(&after);
        let positions = before_blocks
            .keys()
            .chain(after_blocks.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        let mut changes = Vec::new();
        for key in positions {
            let previous = before_blocks.get(&key).cloned();
            let next = after_blocks.get(&key).cloned();
            if previous == next {
                continue;
            }
            changes.push(BlockChange {
                pos: IVec3::new(key[0], key[1], key[2]),
                before: previous,
                after: next,
            });
        }
        Ok(changes)
    }

    fn read_index(&self) -> Result<IndexFile> {
        let path = confined_read_path(&self.root, Path::new(INDEX_FILE))
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
        match fs::read(path) {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).map_err(|error| {
                    WorldEditError::Parse(format!("snapshot index is not UTF-8: {error}"))
                })?;
                let index: IndexFile = toml::from_str(&text).map_err(|error| {
                    WorldEditError::Parse(format!("invalid snapshot index: {error}"))
                })?;
                if index.version != INDEX_VERSION {
                    return Err(WorldEditError::UnsupportedFormat(index.version));
                }
                Ok(index)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(IndexFile::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn write_index(&self, index: &IndexFile) -> Result<()> {
        let mut index = IndexFile {
            version: INDEX_VERSION,
            snapshots: index.snapshots.clone(),
        };
        index.snapshots.sort_by_key(|snapshot| snapshot.id);
        let text = toml::to_string_pretty(&index).map_err(|error| {
            WorldEditError::Io(format!("cannot encode snapshot index: {error}"))
        })?;
        let path = confined_write_path(&self.root, Path::new(INDEX_FILE))
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
        atomic_write(&path, text.as_bytes())?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct IndexFile {
    version: u32,
    snapshots: Vec<SnapshotMeta>,
}

impl Default for IndexFile {
    fn default() -> Self {
        Self {
            version: INDEX_VERSION,
            snapshots: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SnapshotPayload {
    world_id: String,
    min: [i32; 3],
    max: [i32; 3],
    shape: SelectionShape,
    palette: Vec<String>,
    chunks: Vec<ChunkPayload>,
}

#[derive(Serialize, Deserialize)]
struct ChunkPayload {
    cx: i32,
    cz: i32,
    offsets: Vec<u32>,
    blocks: Vec<u16>,
    block_entities: Vec<EntityPayload>,
}

#[derive(Serialize, Deserialize)]
struct EntityPayload {
    offset: u32,
    nbt: Vec<u8>,
}

fn encode_payload(payload: &SnapshotPayload) -> Result<Vec<u8>> {
    let body = postcard::to_allocvec(payload)?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&body)?;
    let compressed = encoder.finish()?;
    let mut bytes = Vec::with_capacity(SNAPSHOT_MAGIC.len() + 4 + compressed.len());
    bytes.extend_from_slice(&SNAPSHOT_MAGIC);
    bytes.extend_from_slice(&SNAPSHOT_FORMAT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&compressed);
    Ok(bytes)
}

fn decode_payload(bytes: &[u8], meta: &SnapshotMeta) -> Result<Snapshot> {
    if bytes.len() < SNAPSHOT_MAGIC.len() + 4 {
        return Err(WorldEditError::Parse(format!(
            "snapshot {} is truncated",
            meta.id
        )));
    }
    if bytes[..SNAPSHOT_MAGIC.len()] != SNAPSHOT_MAGIC {
        return Err(WorldEditError::Parse(format!(
            "snapshot {} is not a WorldEdit snapshot",
            meta.id
        )));
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != SNAPSHOT_FORMAT_VERSION {
        return Err(WorldEditError::UnsupportedFormat(version));
    }
    if meta.compressed_size != 0 && meta.compressed_size != bytes.len() as u64 {
        return Err(WorldEditError::Parse(format!(
            "snapshot {} has size {}, expected {}",
            meta.id,
            bytes.len(),
            meta.compressed_size
        )));
    }

    let decoder = GzDecoder::new(&bytes[8..]);
    let mut raw = Vec::new();
    decoder
        .take(MAX_DECOMPRESSED_BYTES)
        .read_to_end(&mut raw)
        .map_err(|error| {
            WorldEditError::Parse(format!("snapshot {} has invalid data: {error}", meta.id))
        })?;
    let (payload, rest) = postcard::take_from_bytes::<SnapshotPayload>(&raw)?;
    if !rest.is_empty() {
        return Err(WorldEditError::Parse(format!(
            "snapshot {} has trailing data",
            meta.id
        )));
    }

    let min = IVec3::new(payload.min[0], payload.min[1], payload.min[2]);
    let max = IVec3::new(payload.max[0], payload.max[1], payload.max[2]);
    if min != meta.min || max != meta.max || payload.world_id != meta.world_id {
        return Err(WorldEditError::Parse(format!(
            "snapshot {} metadata does not match its index entry",
            meta.id
        )));
    }
    if payload.palette.is_empty() {
        return Err(WorldEditError::Parse(format!(
            "snapshot {} has an empty palette",
            meta.id
        )));
    }
    if payload.palette.len() > MAX_PALETTE_ENTRIES {
        return Err(WorldEditError::PaletteFull);
    }

    let size = (max - min + IVec3::ONE).max(IVec3::ONE);
    let width = u32::try_from(size.x).map_err(|_| WorldEditError::InvalidSize(size))?;
    let depth = u32::try_from(size.z).map_err(|_| WorldEditError::InvalidSize(size))?;

    let mut blocks = Vec::new();
    let mut block_entities = Vec::new();
    for chunk in payload.chunks {
        if chunk.offsets.len() != chunk.blocks.len() {
            return Err(WorldEditError::Parse(format!(
                "snapshot {} chunk ({}, {}) is malformed",
                meta.id, chunk.cx, chunk.cz
            )));
        }
        for (&offset, &palette_index) in chunk.offsets.iter().zip(&chunk.blocks) {
            if usize::from(palette_index) >= payload.palette.len() {
                return Err(WorldEditError::InvalidPaletteIndex(palette_index));
            }
            let pos = decode_offset(min, width, depth, offset)?;
            if pos.x.div_euclid(16) != chunk.cx || pos.z.div_euclid(16) != chunk.cz {
                return Err(WorldEditError::Parse(format!(
                    "snapshot {} chunk ({}, {}) contains a block outside it",
                    meta.id, chunk.cx, chunk.cz
                )));
            }
            if pos.x < min.x
                || pos.y < min.y
                || pos.z < min.z
                || pos.x > max.x
                || pos.y > max.y
                || pos.z > max.z
            {
                return Err(WorldEditError::Parse(format!(
                    "snapshot {} contains a block outside its bounds",
                    meta.id
                )));
            }
            blocks.push((pos, palette_index));
        }
        for entity in chunk.block_entities {
            let pos = decode_offset(min, width, depth, entity.offset)?;
            block_entities.push((pos, decode_nbt(&entity.nbt)?));
        }
    }
    if blocks.len() as u64 != meta.block_count {
        return Err(WorldEditError::Parse(format!(
            "snapshot {} holds {} blocks, expected {}",
            meta.id,
            blocks.len(),
            meta.block_count
        )));
    }

    Ok(Snapshot {
        meta: meta.clone(),
        shape: payload.shape,
        palette: payload.palette,
        blocks,
        block_entities,
    })
}

fn decode_offset(min: IVec3, width: u32, depth: u32, offset: u32) -> Result<IVec3> {
    let plane = width.checked_mul(depth).ok_or(WorldEditError::Parse(
        "snapshot region dimensions overflow".to_owned(),
    ))?;
    if plane == 0 {
        return Err(WorldEditError::Parse(
            "snapshot region has zero area".to_owned(),
        ));
    }
    let relative_y = offset / plane;
    let remainder = offset % plane;
    let relative_z = remainder / width;
    let relative_x = remainder % width;
    Ok(IVec3::new(
        min.x + relative_x as i32,
        min.y + relative_y as i32,
        min.z + relative_z as i32,
    ))
}

fn encode_nbt(nbt: &Nbt) -> Result<Vec<u8>> {
    let root = NamedTag {
        name: JavaString::from(""),
        tag: nbt.clone(),
    };
    write_named(&root, Limits::default())
        .map_err(|error| WorldEditError::Parse(format!("cannot encode block entity NBT: {error}")))
}

fn decode_nbt(bytes: &[u8]) -> Result<Nbt> {
    let (root, _) = read_named(bytes, Limits::default()).map_err(|error| {
        WorldEditError::Parse(format!("cannot decode block entity NBT: {error}"))
    })?;
    Ok(root.tag)
}

fn ensure_ready(world: &mut dyn WorldEditWorld, chunks: &[(i32, i32)]) -> Result<()> {
    if chunks.is_empty() {
        return Ok(());
    }
    let fallback = chunks[0];
    match world.ensure_chunks(chunks) {
        ChunkReadiness::Ready => Ok(()),
        ChunkReadiness::Pending(missing) => Err(WorldEditError::ChunkNotLoaded(
            missing.first().copied().unwrap_or(fallback),
        )),
        ChunkReadiness::Failed(missing) => Err(WorldEditError::ChunkNotLoaded(
            missing.first().map(|(chunk, _)| *chunk).unwrap_or(fallback),
        )),
    }
}

fn validate_name(name: &str) -> Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(WorldEditError::Parse(
            "a snapshot name cannot be empty".to_owned(),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(WorldEditError::Parse(
            "a snapshot name cannot contain control characters".to_owned(),
        ));
    }
    Ok(())
}

fn block_entity_at(entities: &[(IVec3, Nbt)], pos: IVec3) -> Option<Nbt> {
    entities
        .iter()
        .find(|(candidate, _)| *candidate == pos)
        .map(|(_, nbt)| nbt.clone())
}

fn same_block(before: Option<&StoredBlock>, after: &StoredBlock) -> bool {
    match before {
        Some(before) => before.state == after.state && before.nbt == after.nbt,
        None => after.state == "minecraft:air" && after.nbt.is_none(),
    }
}

fn normalized_blocks(snapshot: &Snapshot) -> BTreeMap<[i32; 3], StoredBlock> {
    snapshot
        .blocks
        .iter()
        .filter_map(|(pos, palette_index)| {
            let state = snapshot.palette.get(usize::from(*palette_index))?.clone();
            let nbt = block_entity_at(&snapshot.block_entities, *pos);
            if state == "minecraft:air" && nbt.is_none() {
                return None;
            }
            Some(([pos.x, pos.y, pos.z], StoredBlock { state, nbt }))
        })
        .collect()
}
