//! On-disk modular structures, their RAM cache, and direct paste APIs.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
    time::SystemTime,
};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::storage::{atomic_write, confined_read_path, confined_write_path, ensure_data_dir};
use crate::types::{ModularBlock, Nbt};
use crate::world::{WorldEditWorld, chunk_of};

/// The current module file version.
pub const FORMAT_VERSION: u32 = 1;

/// The four magic bytes every module file starts with.
pub const MAGIC: [u8; 4] = *b"SWEM";

/// Magic bytes of a gzip-compressed `SWEM` module.
pub const MAGIC_COMPRESSED: [u8; 4] = *b"SWEZ";

/// A module tag that, when set to `true`, makes pastes write air cells too.
pub const AIR_TAG: &str = "worldedit.air";

/// How a module is serialized when saved through [`ModuleLibrary::save_with_format`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModuleFormat {
    /// `SWEM` + version + postcard payload (the byte-stable default).
    #[default]
    Postcard,
    /// `SWEZ` + version + gzipped `SWEM` payload.
    CompressedPostcard,
    /// Sponge schematic v3 (`.schem`), gzipped NBT.
    SchematicV3,
}

/// The serialized body of a module file, between the header and the bytes.
#[derive(serde::Serialize, serde::Deserialize)]
struct ModulePayload {
    name: String,
    size: [i32; 3],
    palette: Vec<String>,
    blocks: Vec<u16>,
    block_entities: Vec<(i32, i32, i32, Vec<u8>)>,
    tags: BTreeMap<String, String>,
}

#[derive(Clone)]
struct CacheEntry {
    module: Arc<ModularBlock>,
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
}

impl CacheEntry {
    fn matches(&self, path: &Path, modified: Option<SystemTime>, len: u64) -> bool {
        self.path == path && self.modified == modified && self.len == len
    }
}

pub struct ModuleLibrary {
    root: PathBuf,
    cache: RwLock<HashMap<String, CacheEntry>>,
}

impl ModuleLibrary {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn module_path(&self, name: &str) -> PathBuf {
        self.root.join(format!("{name}.bin"))
    }

    /// The `.schem` path of a module. The name is reduced to safe path characters.
    pub fn schematic_path(&self, name: &str) -> PathBuf {
        let safe = sanitize_path_component(name);
        self.root.join(format!("{safe}.schem"))
    }

    /// Load a module from either a `.bin` or a `.schem` file.
    pub fn load(&self, name: &str) -> Result<Arc<ModularBlock>> {
        self.load_any(name)
    }

    /// Try `.bin` first (uncompressed or compressed), then fall back to `.schem`.
    pub fn load_any(&self, name: &str) -> Result<Arc<ModularBlock>> {
        sanitize_name(name)?;
        let bin = self.module_path(name);
        match fs::metadata(&bin) {
            Ok(_) => return self.load_path(name, &bin, false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(WorldEditError::Io(error.to_string())),
        }
        let schem = self.schematic_path(name);
        match fs::metadata(&schem) {
            Ok(_) => self.load_path(name, &schem, true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(WorldEditError::NotFound(name.to_owned()))
            }
            Err(error) => Err(WorldEditError::Io(error.to_string())),
        }
    }

    fn load_path(&self, name: &str, path: &Path, schematic: bool) -> Result<Arc<ModularBlock>> {
        let file_name = path
            .file_name()
            .ok_or_else(|| WorldEditError::Parse(format!("invalid module name `{name}`")))?;
        let confined = confined_read_path(&self.root, Path::new(file_name))
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
        let path = confined.as_path();
        let meta = fs::metadata(path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => WorldEditError::NotFound(name.to_owned()),
            _ => WorldEditError::Io(error.to_string()),
        })?;
        let modified = meta.modified().ok();
        let len = meta.len();
        if let Some(entry) = self
            .cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            && entry.matches(path, modified, len)
        {
            return Ok(Arc::clone(&entry.module));
        }
        let bytes = fs::read(path)?;
        let mut module = if schematic {
            crate::schematic::load_schematic(&bytes)?.0
        } else {
            decode_module(&bytes)?
        };
        if schematic {
            module.name = name.to_owned();
        }
        let module = Arc::new(module);
        self.cache_insert(name, Arc::clone(&module), path.to_path_buf(), modified, len);
        Ok(module)
    }

    pub fn insert(&self, module: ModularBlock) -> Arc<ModularBlock> {
        let module = Arc::new(module);
        let name = module.name.clone();
        let path = self.module_path(&name);
        let meta = fs::metadata(&path).ok();
        self.cache_insert(
            &name,
            Arc::clone(&module),
            path,
            meta.as_ref().and_then(|meta| meta.modified().ok()),
            meta.as_ref().map_or(0, fs::Metadata::len),
        );
        module
    }

    pub fn cached(&self, name: &str) -> Option<Arc<ModularBlock>> {
        self.cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .map(|entry| Arc::clone(&entry.module))
    }

    pub fn list(&self) -> Result<Vec<String>> {
        ensure_data_dir(&self.root).map_err(|error| WorldEditError::Io(error.to_string()))?;
        let read = match fs::read_dir(&self.root) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(WorldEditError::Io(error.to_string())),
        };
        let mut names = BTreeSet::new();
        for entry in read {
            let entry = entry.map_err(|error| WorldEditError::Io(error.to_string()))?;
            let path = entry.path();
            let extension = path.extension().and_then(|ext| ext.to_str());
            if extension != Some("bin") && extension != Some("schem") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if sanitize_name(stem).is_ok() {
                names.insert(stem.to_owned());
            }
        }
        Ok(names.into_iter().collect())
    }

    pub fn save(&self, module: &ModularBlock) -> Result<PathBuf> {
        sanitize_name(&module.name)?;
        let bytes = encode_module(module)?;
        let path = confined_write_path(&self.root, &PathBuf::from(format!("{}.bin", module.name)))
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
        atomic_write(&path, &bytes)?;
        self.cache_saved(module, &path, bytes.len() as u64);
        Ok(path)
    }

    /// Save as a gzipped `SWEZ` container under the usual `.bin` path.
    pub fn save_compressed(&self, module: &ModularBlock) -> Result<PathBuf> {
        sanitize_name(&module.name)?;
        let bytes = encode_module_compressed(module)?;
        let path = confined_write_path(&self.root, &PathBuf::from(format!("{}.bin", module.name)))
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
        atomic_write(&path, &bytes)?;
        self.cache_saved(module, &path, bytes.len() as u64);
        Ok(path)
    }

    /// Save as a Sponge v3 schematic under `<name>.schem`.
    pub fn save_schematic(&self, module: &ModularBlock, data_version: i32) -> Result<PathBuf> {
        sanitize_name(&module.name)?;
        let bytes = crate::schematic::save_schematic(module, data_version)?;
        let path = confined_write_path(
            &self.root,
            &PathBuf::from(format!("{}.schem", sanitize_path_component(&module.name))),
        )
        .map_err(|error| WorldEditError::Io(error.to_string()))?;
        atomic_write(&path, &bytes)?;
        self.cache_saved(module, &path, bytes.len() as u64);
        Ok(path)
    }

    /// Save through an explicit [`ModuleFormat`].
    pub fn save_with_format(&self, module: &ModularBlock, format: ModuleFormat) -> Result<PathBuf> {
        match format {
            ModuleFormat::Postcard => self.save(module),
            ModuleFormat::CompressedPostcard => self.save_compressed(module),
            ModuleFormat::SchematicV3 => {
                self.save_schematic(module, crate::schematic::DEFAULT_DATA_VERSION)
            }
        }
    }

    /// Load a `.schem` module by name.
    pub fn load_schematic(&self, name: &str) -> Result<Arc<ModularBlock>> {
        sanitize_name(name)?;
        let path = self.schematic_path(name);
        self.load_path(name, &path, true)
    }

    pub fn delete(&self, name: &str) -> Result<bool> {
        sanitize_name(name)?;
        let mut existed = false;
        for path in [self.module_path(name), self.schematic_path(name)] {
            match fs::remove_file(&path) {
                Ok(()) => existed = true,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(WorldEditError::Io(error.to_string())),
            }
        }
        self.cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
        Ok(existed)
    }

    pub fn reload_all(&self) -> Result<usize> {
        let mut reloaded = 0;
        for name in self.list()? {
            let bin = self.module_path(&name);
            let loaded = if bin.exists() {
                self.load_path(&name, &bin, false)
            } else {
                self.load_path(&name, &self.schematic_path(&name), true)
            };
            if loaded.is_ok() {
                reloaded += 1;
            }
        }
        Ok(reloaded)
    }

    fn cache_saved(&self, module: &ModularBlock, path: &Path, len: u64) {
        let meta = fs::metadata(path).ok();
        self.cache_insert(
            &module.name,
            Arc::new(module.clone()),
            path.to_path_buf(),
            meta.as_ref().and_then(|meta| meta.modified().ok()),
            meta.as_ref().map_or(len, fs::Metadata::len),
        );
    }

    fn cache_insert(
        &self,
        name: &str,
        module: Arc<ModularBlock>,
        path: PathBuf,
        modified: Option<SystemTime>,
        len: u64,
    ) {
        self.cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                name.to_owned(),
                CacheEntry {
                    module,
                    path,
                    modified,
                    len,
                },
            );
    }
}

/// Reject names that would escape the library root or confuse a shell.
fn sanitize_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || Path::new(name).is_absolute()
        || name == "."
        || name == ".."
        || name.contains("..")
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(WorldEditError::Parse(format!(
            "invalid module name `{name}`"
        )));
    }
    Ok(())
}

/// Reduce a module name to characters that are safe in a file name.
fn sanitize_path_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .collect();
    if cleaned.is_empty() {
        "module".to_owned()
    } else {
        cleaned
    }
}

fn cell_count(size: IVec3) -> Option<usize> {
    if size.x <= 0 || size.y <= 0 || size.z <= 0 {
        return None;
    }
    let cells = i64::from(size.x) * i64::from(size.y) * i64::from(size.z);
    usize::try_from(cells).ok()
}

fn validate(module: &ModularBlock) -> Result<()> {
    let cells = cell_count(module.size).ok_or(WorldEditError::InvalidSize(module.size))?;
    if module.blocks.len() != cells {
        return Err(WorldEditError::InvalidSize(module.size));
    }
    if module.palette.is_empty() {
        return Err(WorldEditError::InvalidPaletteIndex(0));
    }
    for &index in &module.blocks {
        if index as usize >= module.palette.len() {
            return Err(WorldEditError::InvalidPaletteIndex(index));
        }
    }
    Ok(())
}

fn encode_nbt(nbt: &Nbt) -> Result<Vec<u8>> {
    let root = sunrise_core::nbt::NamedTag {
        name: sunrise_core::nbt::JavaString::from(""),
        tag: nbt.clone(),
    };
    sunrise_core::nbt::write_named(&root, sunrise_core::nbt::Limits::default())
        .map_err(|error| WorldEditError::Parse(format!("cannot encode block entity NBT: {error}")))
}

fn decode_nbt(bytes: &[u8]) -> Result<Nbt> {
    let (root, _) = sunrise_core::nbt::read_named(bytes, sunrise_core::nbt::Limits::default())
        .map_err(|error| {
            WorldEditError::Parse(format!("cannot decode block entity NBT: {error}"))
        })?;
    Ok(root.tag)
}

/// Serialize a module to `SWEM` + version + postcard payload.
pub fn encode_module(module: &ModularBlock) -> Result<Vec<u8>> {
    validate(module)?;
    let payload = ModulePayload {
        name: module.name.clone(),
        size: [module.size.x, module.size.y, module.size.z],
        palette: module.palette.clone(),
        blocks: module.blocks.clone(),
        block_entities: module
            .block_entities
            .iter()
            .map(|(pos, nbt)| Ok((pos.x, pos.y, pos.z, encode_nbt(nbt)?)))
            .collect::<Result<Vec<_>>>()?,
        tags: module.tags.clone(),
    };
    let body = postcard::to_allocvec(&payload)?;
    let mut bytes = Vec::with_capacity(MAGIC.len() + 4 + body.len());
    bytes.extend_from_slice(&MAGIC);
    bytes.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&body);
    Ok(bytes)
}

/// Serialize a module to `SWEZ` + version + gzipped `SWEM` bytes.
pub fn encode_module_compressed(module: &ModularBlock) -> Result<Vec<u8>> {
    let inner = encode_module(module)?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&inner)?;
    let compressed = encoder.finish()?;
    let mut bytes = Vec::with_capacity(MAGIC_COMPRESSED.len() + 4 + compressed.len());
    bytes.extend_from_slice(&MAGIC_COMPRESSED);
    bytes.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    bytes.extend_from_slice(&compressed);
    Ok(bytes)
}

/// Parse and validate a module file in either `SWEM` or `SWEZ` form.
pub fn decode_module(bytes: &[u8]) -> Result<ModularBlock> {
    if bytes.len() >= MAGIC_COMPRESSED.len() + 4 && bytes[..4] == MAGIC_COMPRESSED {
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != FORMAT_VERSION {
            return Err(WorldEditError::UnsupportedFormat(version));
        }
        let mut decoder = GzDecoder::new(&bytes[8..]);
        let mut inner = Vec::new();
        decoder.read_to_end(&mut inner).map_err(|error| {
            WorldEditError::Parse(format!("invalid compressed module: {error}"))
        })?;
        return decode_module(&inner);
    }
    if bytes.len() < MAGIC.len() + 4 || bytes[..MAGIC.len()] != MAGIC {
        return Err(WorldEditError::Parse("not a WorldEdit module".to_owned()));
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != FORMAT_VERSION {
        return Err(WorldEditError::UnsupportedFormat(version));
    }
    let payload: ModulePayload = postcard::from_bytes(&bytes[8..])?;
    let size = IVec3::new(payload.size[0], payload.size[1], payload.size[2]);
    let module = ModularBlock {
        name: payload.name,
        size,
        palette: payload.palette,
        blocks: payload.blocks,
        block_entities: payload
            .block_entities
            .iter()
            .map(|(x, y, z, nbt)| Ok((IVec3::new(*x, *y, *z), decode_nbt(nbt)?)))
            .collect::<Result<Vec<_>>>()?,
        tags: payload.tags,
    };
    validate(&module)?;
    Ok(module)
}

/// Write an encoded module to `path` atomically through a sibling `.tmp` file.
pub fn encode_to_file(module: &ModularBlock, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let bytes = encode_module(module)?;
    atomic_write(path, &bytes)?;
    Ok(())
}

/// Read and decode a module file.
pub fn decode_from_file(path: impl AsRef<Path>) -> Result<ModularBlock> {
    let bytes = fs::read(path)?;
    decode_module(&bytes)
}

fn is_air_state(state: &str) -> bool {
    let name = state.split('[').next().unwrap_or(state).trim();
    matches!(
        name,
        "air"
            | "cave_air"
            | "void_air"
            | "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
    )
}

/// Every cell of `module` that should be written: its palette index, state,
/// relative position and optional block entity.
fn writable_cells<'a>(
    module: &'a ModularBlock,
    include_air: bool,
) -> impl Iterator<Item = (IVec3, &'a str, Option<&'a Nbt>)> + 'a {
    let entities: HashMap<IVec3, &Nbt> = module
        .block_entities
        .iter()
        .map(|(pos, nbt)| (*pos, nbt))
        .collect();
    module
        .blocks
        .iter()
        .enumerate()
        .filter_map(move |(index, &palette_index)| {
            let pos = module.position_of(index)?;
            let state = module.palette.get(palette_index as usize)?;
            if !include_air && is_air_state(state) {
                return None;
            }
            Some((pos, state.as_str(), entities.get(&pos).copied()))
        })
}

fn writes_air(module: &ModularBlock) -> bool {
    module
        .tags
        .get(AIR_TAG)
        .is_some_and(|value| value == "true")
}

/// Place a structure's cells in the world without any history or notifications.
pub fn inject_module_into_chunk(
    world: &mut dyn WorldEditWorld,
    module: &ModularBlock,
    origin: IVec3,
) -> Result<usize> {
    let mut writes = 0;
    for (pos, state, nbt) in writable_cells(module, writes_air(module)) {
        if world.set_block(origin + pos, state, nbt).is_ok() {
            writes += 1;
        }
    }
    Ok(writes)
}

/// Paste a structure with block/particle notifications; returns the block count.
pub fn paste_module(
    world: &mut dyn WorldEditWorld,
    module: &ModularBlock,
    origin: IVec3,
) -> Result<usize> {
    let mut writes = 0;
    let mut by_chunk: BTreeMap<(i32, i32), Vec<IVec3>> = BTreeMap::new();
    for (pos, state, nbt) in writable_cells(module, writes_air(module)) {
        let target = origin + pos;
        if world.set_block(target, state, nbt).is_ok() {
            writes += 1;
            by_chunk.entry(chunk_of(target)).or_default().push(target);
        }
    }
    for (chunk, positions) in by_chunk {
        world.notify_chunk(chunk, &positions);
    }
    Ok(writes)
}
