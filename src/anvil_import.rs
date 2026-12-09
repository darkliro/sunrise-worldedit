//! Read-only mounts of solo `.mca` saves and the clipper tool.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use glam::IVec3;

use sunrise_core::nbt::numeric_int;
use sunrise_core::position::ChunkPos;
use sunrise_world::chunk::BlockState;
use sunrise_world::region::RegionFile;

use crate::error::{Result, WorldEditError};
use crate::types::{CuboidSelection, ModularBlock, Nbt, ParsedState};

/// The bottom of the build height read from a saved chunk.
pub const MIN_Y: i32 = -64;
/// How many block layers a chunk spans (world y `MIN_Y..=MIN_Y + HEIGHT - 1`).
pub const HEIGHT: i32 = 384;
/// Cells in one 16x16x16 section.
const SECTION_CELLS: usize = 16 * 16 * 16;
/// The largest selection [`clip_selection`] will read (64 Mi blocks).
const MAX_SELECTION_VOLUME: u64 = 64 * 1024 * 1024;

/// A mounted solo world directory (`<path>/region/r.x.z.mca`).
#[derive(Clone, Debug)]
pub struct SoloWorld {
    pub name: String,
    pub path: PathBuf,
    /// Decoded chunks, keyed by chunk coordinate. A mount is read-only and a
    /// solo save does not change under a running server, so the decoded form
    /// can be reused by every clip through the same mount.
    cache: Arc<Mutex<HashMap<(i32, i32), ImportedChunk>>>,
}

impl SoloWorld {
    pub fn mount(name: impl Into<String>, path: impl AsRef<Path>) -> Result<Self> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(WorldEditError::Usage(
                "a mounted world needs a name".to_owned(),
            ));
        }
        let path = path.as_ref();
        if path.as_os_str().is_empty() {
            return Err(WorldEditError::Usage(
                "a mounted world needs a path".to_owned(),
            ));
        }
        if !path.join("region").is_dir() {
            return Err(WorldEditError::NotFound(format!(
                "{} (no region directory)",
                path.display()
            )));
        }
        Ok(Self {
            name,
            path: path.to_path_buf(),
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// The region file that holds `chunk`.
    pub fn chunk_path(&self, chunk: (i32, i32)) -> PathBuf {
        let (cx, cz) = chunk;
        self.path
            .join("region")
            .join(format!("r.{}.{}.mca", cx >> 16, cz >> 16))
    }

    /// Whether the save holds `chunk` (cached or present in its region file).
    pub fn has_chunk(&self, chunk: (i32, i32)) -> bool {
        if self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&chunk)
        {
            return true;
        }
        let path = self.chunk_path(chunk);
        if !path.is_file() {
            return false;
        }
        RegionFile::open(&path)
            .ok()
            .and_then(|mut region| region.read(ChunkPos::new(chunk.0, chunk.1)).ok())
            .flatten()
            .is_some()
    }
}

/// The decoded blocks of one 16x16 column, spanning the full build height.
#[derive(Clone, Debug)]
pub struct ImportedChunk {
    pub chunk: (i32, i32),
    pub min_y: i32,
    pub height: i32,
    /// x-fastest, then z, then y; `None` where no section exists.
    pub states: Vec<Option<String>>,
    pub block_entities: Vec<(IVec3, Nbt)>,
}

impl ImportedChunk {
    pub fn state(&self, pos: IVec3) -> Option<&str> {
        if !(0..16).contains(&pos.x) || !(0..16).contains(&pos.z) {
            return None;
        }
        let y = pos.y - self.min_y;
        if !(0..self.height).contains(&y) {
            return None;
        }
        let index = ((y as usize * 16) + pos.z as usize) * 16 + pos.x as usize;
        self.states.get(index).and_then(|s| s.as_deref())
    }
}

/// The clipper's two corners, or one whole selected chunk.
#[derive(Clone, Debug, Default)]
pub struct Clipper {
    pub pos1: Option<IVec3>,
    pub pos2: Option<IVec3>,
    pub chunk: Option<(i32, i32)>,
}

impl Clipper {
    pub fn new() -> Self {
        Self::default()
    }

    /// Left click sets the first corner, right click the second. A shift click
    /// selects the clicked chunk as a whole and clears both corners.
    pub fn set_corner(&mut self, pos: IVec3, second: bool, whole_chunk: bool) {
        if whole_chunk {
            self.chunk = Some((pos.x.div_euclid(16), pos.z.div_euclid(16)));
            self.pos1 = None;
            self.pos2 = None;
        } else {
            // Two clicks describe a box; a stale whole-chunk pick must not win.
            self.chunk = None;
            if second {
                self.pos2 = Some(pos);
            } else {
                self.pos1 = Some(pos);
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn selection(&self, world_id: impl Into<String>) -> Result<CuboidSelection> {
        if let Some((cx, cz)) = self.chunk {
            return Ok(CuboidSelection::new(
                world_id,
                IVec3::new(cx * 16, MIN_Y, cz * 16),
                IVec3::new(cx * 16 + 15, MIN_Y + HEIGHT - 1, cz * 16 + 15),
            ));
        }
        match (self.pos1, self.pos2) {
            (Some(pos1), Some(pos2)) => Ok(CuboidSelection::new(world_id, pos1, pos2)),
            _ => Err(WorldEditError::NoSelection),
        }
    }
}

/// Read one chunk from a mounted solo world.
pub fn read_chunk(world: &SoloWorld, chunk: (i32, i32)) -> Result<ImportedChunk> {
    if let Some(cached) = world
        .cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&chunk)
        .cloned()
    {
        return Ok(cached);
    }

    let (cx, cz) = chunk;
    let path = world.chunk_path(chunk);
    if !path.is_file() {
        return Err(WorldEditError::NotFound(format!(
            "chunk ({cx}, {cz}): {} does not exist",
            path.display()
        )));
    }
    let mut region = RegionFile::open(&path).map_err(|e| map_io(&path, e))?;
    let record = region
        .read(ChunkPos::new(cx, cz))
        .map_err(|e| WorldEditError::Io(format!("{}: {e}", path.display())))?
        .ok_or_else(|| {
            WorldEditError::NotFound(format!(
                "chunk ({cx}, {cz}) is not present in {}",
                path.display()
            ))
        })?;
    let root = record
        .nbt(sunrise_core::nbt::Limits::default())
        .map_err(|e| WorldEditError::Io(format!("{}: {e}", path.display())))?;

    let imported = parse_chunk(chunk, &root.tag)?;
    world
        .cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(chunk, imported.clone());
    Ok(imported)
}

fn map_io(path: &Path, error: std::io::Error) -> WorldEditError {
    if error.kind() == std::io::ErrorKind::NotFound {
        WorldEditError::NotFound(format!("{} does not exist", path.display()))
    } else {
        WorldEditError::Io(format!("{}: {error}", path.display()))
    }
}

/// Decode the chunk compound into the full-height state column.
fn parse_chunk(chunk: (i32, i32), root: &Nbt) -> Result<ImportedChunk> {
    // 1.18+ chunks store their fields on the root compound; older saves nest
    // them under `Level`.
    let tag = match root.get("Level") {
        Some(inner @ Nbt::Compound(_)) => inner,
        _ => root,
    };

    if let Some(x) = tag.get("xPos").and_then(numeric_int)
        && x != chunk.0
    {
        return Err(WorldEditError::Parse(format!(
            "chunk ({}, {}) stores xPos {x}",
            chunk.0, chunk.1
        )));
    }
    if let Some(z) = tag.get("zPos").and_then(numeric_int)
        && z != chunk.1
    {
        return Err(WorldEditError::Parse(format!(
            "chunk ({}, {}) stores zPos {z}",
            chunk.0, chunk.1
        )));
    }

    let mut states = vec![None; 16 * HEIGHT as usize * 16];
    let sections = tag
        .get("sections")
        .or_else(|| tag.get("Sections"))
        .and_then(|value| match value {
            Nbt::List(list) => Some(list.as_slice()),
            _ => None,
        })
        .unwrap_or(&[]);

    for section in sections {
        let Some(section_y) = section.get("Y").and_then(numeric_int) else {
            continue;
        };
        let min_section = MIN_Y.div_euclid(16);
        let max_section = (MIN_Y + HEIGHT - 1).div_euclid(16);
        if !(min_section..=max_section).contains(&section_y) {
            // A section outside the build height (a modded or newer save).
            continue;
        }
        let Some(decoded) = decode_section(section)? else {
            continue;
        };
        let base_y = section_y * 16 - MIN_Y;
        for local_y in 0..16i32 {
            let y_index = (base_y + local_y) as usize;
            if y_index >= HEIGHT as usize {
                continue;
            }
            for z in 0..16usize {
                for x in 0..16usize {
                    let cell = (local_y as usize * 16 + z) * 16 + x;
                    if let Some(&index) = decoded.indices.get(cell)
                        && let Some(state) = decoded.palette.get(index as usize)
                    {
                        states[(y_index * 16 + z) * 16 + x] = Some(state.clone());
                    }
                }
            }
        }
    }

    let block_entities = read_block_entities(tag)?;

    Ok(ImportedChunk {
        chunk,
        min_y: MIN_Y,
        height: HEIGHT,
        states,
        block_entities,
    })
}

struct DecodedSection {
    palette: Vec<String>,
    indices: Vec<u32>,
}

/// One section's palette and 4096 cell indices, `None` for an empty section.
fn decode_section(section: &Nbt) -> Result<Option<DecodedSection>> {
    // 1.18+ (`block_states`) and 1.13-1.17 (`Palette`/`BlockStates`).
    if let Some(block_states) = section.get("block_states") {
        let palette_tags = match block_states.get("palette") {
            Some(Nbt::List(list)) => list.as_slice(),
            _ => {
                return Err(WorldEditError::Parse(
                    "section block_states has no palette list".to_owned(),
                ));
            }
        };
        let palette = parse_palette(palette_tags)?;
        let data = match block_states.get("data") {
            Some(Nbt::LongArray(words)) => Some(words.as_slice()),
            _ => None,
        };
        let indices = decode_indices(&palette, data, true)?;
        return Ok(Some(DecodedSection { palette, indices }));
    }

    if let Some(Nbt::List(palette_tags)) = section.get("Palette") {
        let palette = parse_palette(palette_tags)?;
        let data = match section.get("BlockStates") {
            Some(Nbt::LongArray(words)) => Some(words.as_slice()),
            _ => None,
        };
        let indices = decode_indices(&palette, data, false)?;
        return Ok(Some(DecodedSection { palette, indices }));
    }

    if section.get("Blocks").is_some() {
        return Err(WorldEditError::Parse(
            "legacy pre-1.13 section format (numeric `Blocks`) is not supported; \
             re-save the world in a modern version first"
                .to_owned(),
        ));
    }

    // An empty section (all air) has neither palette nor blocks.
    Ok(None)
}

fn parse_palette(tags: &[Nbt]) -> Result<Vec<String>> {
    if tags.is_empty() {
        return Err(WorldEditError::Parse("section palette is empty".to_owned()));
    }
    let mut palette = Vec::with_capacity(tags.len());
    for entry in tags {
        let state = BlockState::from_nbt(entry)
            .map_err(|e| WorldEditError::Parse(format!("invalid block state: {e}")))?;
        let mut parsed = ParsedState::new(state.name);
        for (key, value) in &state.properties {
            parsed.properties.insert(key.clone(), value.clone());
        }
        palette.push(parsed.canonical());
    }
    Ok(palette)
}

fn bits_for_palette(len: usize) -> u32 {
    if len <= 1 {
        return 0;
    }
    // ceil(log2(len)), then vanilla's four-bit floor.
    let bits = usize::BITS - (len - 1).leading_zeros();
    bits.max(4)
}

/// Expand the packed palette indices of one section.
///
/// `padded` is the 1.16+ layout, where an entry never spans two longs; the
/// pre-1.16 `BlockStates` layout packs entries tightly across the array.
fn decode_indices(palette: &[String], data: Option<&[i64]>, padded: bool) -> Result<Vec<u32>> {
    let bits = bits_for_palette(palette.len());
    if bits == 0 {
        return Ok(vec![0; SECTION_CELLS]);
    }
    let Some(data) = data else {
        return Err(WorldEditError::Parse(
            "section palette has no `data` or `BlockStates` array".to_owned(),
        ));
    };
    let bits = bits as usize;
    let mask = (1u64 << bits) - 1;
    let mut indices = Vec::with_capacity(SECTION_CELLS);

    if padded {
        let per_long = 64 / bits;
        let needed = SECTION_CELLS.div_ceil(per_long);
        if data.len() < needed {
            return Err(WorldEditError::Parse(format!(
                "section data holds {} longs, needs {needed}",
                data.len()
            )));
        }
        for cell in 0..SECTION_CELLS {
            let word = (data[cell / per_long] as u64) >> ((cell % per_long) * bits);
            let value = (word & mask) as u32;
            indices.push(value);
        }
    } else {
        let total_bits = SECTION_CELLS * bits;
        let needed = total_bits.div_ceil(64);
        if data.len() < needed {
            return Err(WorldEditError::Parse(format!(
                "section BlockStates holds {} longs, needs {needed}",
                data.len()
            )));
        }
        for cell in 0..SECTION_CELLS {
            let bit = cell * bits;
            let word = bit / 64;
            let shift = bit % 64;
            let mut value = (data[word] as u64) >> shift;
            if shift + bits > 64 {
                value |= (data[word + 1] as u64) << (64 - shift);
            }
            indices.push((value & mask) as u32);
        }
    }

    if let Some(&bad) = indices
        .iter()
        .find(|&&index| index as usize >= palette.len())
    {
        return Err(WorldEditError::Parse(format!(
            "palette index {bad} outside palette of {} states",
            palette.len()
        )));
    }
    Ok(indices)
}

fn read_block_entities(tag: &Nbt) -> Result<Vec<(IVec3, Nbt)>> {
    let list = ["block_entities", "TileEntities"]
        .iter()
        .find_map(|key| match tag.get(key) {
            Some(Nbt::List(list)) => Some(list.as_slice()),
            _ => None,
        });
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    let mut entities = Vec::with_capacity(list.len());
    for entry in list {
        let (Some(x), Some(y), Some(z)) = (
            entry.get("x").and_then(numeric_int),
            entry.get("y").and_then(numeric_int),
            entry.get("z").and_then(numeric_int),
        ) else {
            return Err(WorldEditError::Parse(
                "block entity is missing integer x/y/z".to_owned(),
            ));
        };
        entities.push((IVec3::new(x, y, z), entry.clone()));
    }
    Ok(entities)
}

/// Copy one whole chunk into a `16 x 384 x 16` module.
pub fn clip_chunk(
    world: &SoloWorld,
    chunk: (i32, i32),
    name: &str,
    trim: bool,
) -> Result<ModularBlock> {
    let imported = read_chunk(world, chunk)?;
    let origin = IVec3::new(chunk.0 * 16, MIN_Y, chunk.1 * 16);
    let mut module = ModularBlock::new(name, IVec3::new(16, HEIGHT, 16));
    let mut palette = HashMap::new();
    for y in 0..HEIGHT {
        for z in 0..16 {
            for x in 0..16 {
                if let Some(state) = imported.state(IVec3::new(x, y + MIN_Y, z)) {
                    put_state(&mut module, &mut palette, IVec3::new(x, y, z), state)?;
                }
            }
        }
    }
    for (pos, nbt) in &imported.block_entities {
        let relative = *pos - origin;
        if module.index(relative).is_some() {
            module.set_block_entity(relative, nbt.clone());
        }
    }
    if trim {
        auto_trim(&mut module);
    }
    Ok(module)
}

/// Copy the blocks of a selection (which may span chunks) into a module.
pub fn clip_selection(
    world: &SoloWorld,
    selection: &CuboidSelection,
    name: &str,
    trim: bool,
) -> Result<ModularBlock> {
    // Measure in i64 so a selection built from extreme coordinates is
    // rejected before any i32 size arithmetic can overflow.
    let min = selection.min();
    let max = selection.max();
    let volume = [min.x, min.y, min.z]
        .iter()
        .zip([max.x, max.y, max.z])
        .map(|(&low, high)| (high as i64 - low as i64 + 1).max(1) as u128)
        .product::<u128>();
    if volume > MAX_SELECTION_VOLUME as u128 {
        return Err(WorldEditError::Usage(format!(
            "selection of {volume} blocks is too large to clip (max {MAX_SELECTION_VOLUME})"
        )));
    }

    let mut module = ModularBlock::new(name, selection.size());
    let mut palette = HashMap::new();
    let (min_cx, min_cz) = (min.x.div_euclid(16), min.z.div_euclid(16));
    let (max_cx, max_cz) = (max.x.div_euclid(16), max.z.div_euclid(16));

    for cz in min_cz..=max_cz {
        for cx in min_cx..=max_cx {
            let imported = match read_chunk(world, (cx, cz)) {
                Ok(chunk) => chunk,
                // A chunk with no region file or record is simply air.
                Err(WorldEditError::NotFound(_)) => continue,
                Err(error) => return Err(error),
            };
            let x0 = (cx * 16).max(min.x) - cx * 16;
            let x1 = (cx * 16 + 15).min(max.x) - cx * 16;
            let z0 = (cz * 16).max(min.z) - cz * 16;
            let z1 = (cz * 16 + 15).min(max.z) - cz * 16;
            let y0 = min.y.max(MIN_Y);
            let y1 = max.y.min(MIN_Y + HEIGHT - 1);
            if x0 > x1 || z0 > z1 || y0 > y1 {
                continue;
            }

            for y in y0..=y1 {
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        if let Some(state) = imported.state(IVec3::new(x, y, z)) {
                            let world_pos = IVec3::new(cx * 16 + x, y, cz * 16 + z);
                            put_state(&mut module, &mut palette, world_pos - min, state)?;
                        }
                    }
                }
            }

            for (pos, nbt) in &imported.block_entities {
                if !selection.contains(*pos) {
                    continue;
                }
                let relative = *pos - min;
                if module.index(relative).is_some() {
                    module.set_block_entity(relative, nbt.clone());
                }
            }
        }
    }

    if trim {
        auto_trim(&mut module);
    }
    Ok(module)
}

/// Store `state` at a module-relative position, interning through `cache` so a
/// whole chunk pays one palette lookup per distinct state.
fn put_state(
    module: &mut ModularBlock,
    cache: &mut HashMap<String, u16>,
    pos: IVec3,
    state: &str,
) -> Result<()> {
    if is_air_state(state) {
        return Ok(());
    }
    let index = match cache.get(state) {
        Some(&index) => index,
        None => {
            let index = module.intern(state)?;
            cache.insert(state.to_owned(), index);
            index
        }
    };
    let cell = module.index(pos).ok_or(WorldEditError::OutOfBounds(pos))?;
    module.blocks[cell] = index;
    Ok(())
}

fn is_air_state(state: &str) -> bool {
    let base = state.split('[').next().unwrap_or(state);
    matches!(
        base,
        "air"
            | "cave_air"
            | "void_air"
            | "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
    )
}

/// Crop empty layers from every side of a structure.
pub fn auto_trim(module: &mut ModularBlock) {
    let size = module.size;
    if size.x <= 0 || size.y <= 0 || size.z <= 0 || module.blocks.is_empty() {
        return;
    }

    let (mut min, mut max) = (size, IVec3::splat(-1));
    for (cell, &index) in module.blocks.iter().enumerate() {
        let air = module
            .palette
            .get(index as usize)
            .is_none_or(|state| is_air_state(state));
        if air {
            continue;
        }
        let Some(pos) = module.position_of(cell) else {
            continue;
        };
        min = min.min(pos);
        max = max.max(pos);
    }

    if max.x < min.x {
        // Nothing to keep: a single air cell.
        module.size = IVec3::ONE;
        module.palette = vec!["minecraft:air".to_owned()];
        module.blocks = vec![0];
        module.block_entities.clear();
        return;
    }

    let new_size = max - min + IVec3::ONE;
    let mut blocks =
        Vec::with_capacity((new_size.x as usize) * (new_size.y as usize) * (new_size.z as usize));
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let old = module.index(IVec3::new(x, y, z)).unwrap_or(0);
                blocks.push(module.blocks[old]);
            }
        }
    }

    if min != IVec3::ZERO {
        for (pos, _) in &mut module.block_entities {
            *pos -= min;
        }
    }
    module
        .block_entities
        .retain(|(pos, _)| module_bounds(new_size, *pos));
    module.size = new_size;
    module.blocks = blocks;
}

fn module_bounds(size: IVec3, pos: IVec3) -> bool {
    pos.x >= 0 && pos.y >= 0 && pos.z >= 0 && pos.x < size.x && pos.y < size.y && pos.z < size.z
}
