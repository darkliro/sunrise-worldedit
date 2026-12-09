//! Schematic import and export.
//!
//! The writer emits a Sponge v3 `.schem` tree by default and can also write
//! Sponge v1/v2. The reader accepts gzipped or raw Sponge v1, v2 and v3 trees
//! and legacy MCEdit/WorldEdit `.schematic` files. Only the tags WorldEdit
//! needs are interpreted; unknown tags are ignored and states stay in the
//! canonical textual form the engine uses everywhere else.
//!
//! Legacy `.schematic` files store numeric block ids, which cannot be turned
//! into canonical states without the game's 1.12 block table. The reader
//! therefore requires a [`LegacyBlockMapper`] for those files and returns a
//! clear parse error instead of guessing when one is not supplied.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use glam::IVec3;
use sunrise_core::nbt::{Compound, JavaString, Limits, NamedTag, Tag, read_named, write_named};

use crate::error::{Result, WorldEditError};
use crate::types::{ModularBlock, Nbt};

/// The Sponge schematic version written by [`save_schematic`].
pub const SCHEMATIC_VERSION: i32 = 3;

/// Data version written when the caller has nothing more specific.
pub const DEFAULT_DATA_VERSION: i32 = 0;

/// The DataVersion of the running game, the target of the datafix bridge.
pub const CURRENT_DATA_VERSION: i32 = sunrise_world::DATA_VERSION;

/// A schematic container the reader and writer understand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchematicFormat {
    /// Sponge schematic v1 (`.schem`), block entities in `id`/`x`/`y`/`z` form.
    SpongeV1,
    /// Sponge schematic v2 (`.schem`), block entities in `Id`/`Pos` form.
    SpongeV2,
    /// Sponge schematic v3 (`.schem`), the default writer.
    SpongeV3,
    /// Legacy MCEdit/WorldEdit `.schematic` with numeric block ids.
    LegacySchematic,
}

impl SchematicFormat {
    /// The Sponge `Version` field, or `0` for the legacy format.
    pub const fn version(self) -> i32 {
        match self {
            Self::SpongeV1 => 1,
            Self::SpongeV2 => 2,
            Self::SpongeV3 => 3,
            Self::LegacySchematic => 0,
        }
    }

    /// The usual file extension for this format.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::LegacySchematic => "schematic",
            _ => "schem",
        }
    }

    /// The format suggested by a path's extension.
    ///
    /// This is only a hint: a `.schem` file may be v1, v2 or v3, so the
    /// content wins when [`detect_schematic_format`] is used. A `.schematic`
    /// file always uses the legacy numeric format.
    pub fn from_extension(path: impl AsRef<Path>) -> Option<Self> {
        match path.as_ref().extension()?.to_str()? {
            "schem" => Some(Self::SpongeV3),
            "schematic" => Some(Self::LegacySchematic),
            _ => None,
        }
    }
}

/// Maps legacy numeric block ids to canonical block states.
///
/// The engine has no numeric block table of its own: the table of 1.12 ids is
/// game data that lives in the prepared resources, not in this crate. Callers
/// that have it (a server adapter) implement this trait; callers that do not
/// get a clear [`WorldEditError::Parse`] from the legacy reader.
pub trait LegacyBlockMapper {
    /// Return the canonical state for an id and its 4-bit data value, or
    /// `None` when the pair is unknown.
    fn map(&self, id: u16, data: u8) -> Option<String>;
}

impl<F> LegacyBlockMapper for F
where
    F: Fn(u16, u8) -> Option<String>,
{
    fn map(&self, id: u16, data: u8) -> Option<String> {
        self(id, data)
    }
}

/// Encode `module` as a gzipped Sponge v3 schematic.
pub fn save_schematic(module: &ModularBlock, data_version: i32) -> Result<Vec<u8>> {
    write_schematic(module, SchematicFormat::SpongeV3, data_version)
}

/// Decode a gzipped or raw schematic, detecting the format from its content.
///
/// Legacy `.schematic` files need a [`LegacyBlockMapper`]; use
/// [`load_schematic_with_mapper`] for those.
pub fn load_schematic(bytes: &[u8]) -> Result<(ModularBlock, i32)> {
    load_schematic_with_mapper(bytes, None)
}

/// Decode a schematic, using `mapper` when the input is a legacy `.schematic`.
///
/// The returned version is the Sponge `Version` field, or `0` for legacy files.
pub fn load_schematic_with_mapper(
    bytes: &[u8],
    mapper: Option<&dyn LegacyBlockMapper>,
) -> Result<(ModularBlock, i32)> {
    let format = detect_schematic_format(bytes)?;
    read_schematic_with_format_and_mapper(bytes, format, mapper)
}

/// Write `module` in an explicit format.
///
/// Sponge v1, v2 and v3 are written; the legacy numeric format cannot be
/// written without the same 1.12 id table the reader needs, so it returns
/// [`WorldEditError::UnsupportedFormat`].
pub fn write_schematic(
    module: &ModularBlock,
    format: SchematicFormat,
    data_version: i32,
) -> Result<Vec<u8>> {
    if format == SchematicFormat::LegacySchematic {
        return Err(WorldEditError::UnsupportedFormat(0));
    }
    write_sponge(module, format, data_version)
}

/// Detect a schematic's format from its bytes.
pub fn detect_schematic_format(bytes: &[u8]) -> Result<SchematicFormat> {
    let root = read_root(bytes)?;
    if let Some(version) = compound_get(&root, "Version").and_then(numeric) {
        return match version {
            1 => Ok(SchematicFormat::SpongeV1),
            2 => Ok(SchematicFormat::SpongeV2),
            3 => Ok(SchematicFormat::SpongeV3),
            _ => Err(WorldEditError::UnsupportedFormat(version.max(0) as u32)),
        };
    }
    if compound_get(&root, "Blocks").is_some() {
        return Ok(SchematicFormat::LegacySchematic);
    }
    Err(WorldEditError::Parse(
        "schematic has neither a Version nor a legacy Blocks tag".to_owned(),
    ))
}

/// Detect a schematic's format from its path extension and bytes.
///
/// The content decides when it is recognizable; the extension is used as a
/// hint for an otherwise unidentifiable file (for example a legacy
/// `.schematic` that is missing its `Blocks` tag, which is then rejected by
/// the reader with the precise reason).
pub fn detect_schematic_format_for_path(
    path: impl AsRef<Path>,
    bytes: &[u8],
) -> Result<SchematicFormat> {
    match detect_schematic_format(bytes) {
        Ok(format) => Ok(format),
        Err(error) => match SchematicFormat::from_extension(path) {
            Some(format) => Ok(format),
            None => Err(error),
        },
    }
}

/// Decode a schematic with an explicit format, without a legacy mapper.
pub fn read_schematic_with_format(
    bytes: &[u8],
    format: SchematicFormat,
) -> Result<(ModularBlock, i32)> {
    read_schematic_with_format_and_mapper(bytes, format, None)
}

/// Decode a schematic with an explicit format and optional legacy mapper.
pub fn read_schematic_with_format_and_mapper(
    bytes: &[u8],
    format: SchematicFormat,
    mapper: Option<&dyn LegacyBlockMapper>,
) -> Result<(ModularBlock, i32)> {
    let root = read_root(bytes)?;
    match format {
        SchematicFormat::SpongeV1 | SchematicFormat::SpongeV2 | SchematicFormat::SpongeV3 => {
            if let Some(version) = compound_get(&root, "Version").and_then(numeric)
                && version != format.version()
            {
                return Err(WorldEditError::Parse(format!(
                    "schematic Version {version} does not match requested {}",
                    format.version()
                )));
            }
            read_sponge(&root, format.version())
        }
        SchematicFormat::LegacySchematic => read_legacy(&root, mapper),
    }
}

/// Migrate one saved block entity from `data_version` to the running game.
///
/// `sunrise-world` has the complete server datafix chain, but its public
/// `upgrade_compound` takes a `sunrise-mod-vocab::NbtDataType` that
/// `sunrise-world` does not re-export, so this crate cannot name the argument
/// without adding a direct dependency. Until that re-export exists this is a
/// deliberate bridge stub: data already at [`CURRENT_DATA_VERSION`] passes
/// through unchanged and any other version is reported instead of being
/// silently treated as current. It never invents a datafixer.
///
/// TODO(datafix): call `sunrise_world::datafix::upgrade_compound` here once
/// `sunrise_world` re-exports `NbtDataType`/`NbtUpgradeError` (or a
/// version-taking `upgrade_block_entity` helper).
pub fn migrate_schematic_block_entity(data_version: i32, nbt: Nbt) -> Result<Nbt> {
    if data_version == CURRENT_DATA_VERSION {
        return Ok(nbt);
    }
    if data_version > CURRENT_DATA_VERSION {
        return Err(WorldEditError::Parse(format!(
            "schematic DataVersion {data_version} is newer than the game's {CURRENT_DATA_VERSION}"
        )));
    }
    Err(WorldEditError::UnsupportedFormat(data_version.max(0) as u32))
}

fn write_sponge(
    module: &ModularBlock,
    format: SchematicFormat,
    data_version: i32,
) -> Result<Vec<u8>> {
    let size = module.size;
    if size.x <= 0 || size.y <= 0 || size.z <= 0 {
        return Err(WorldEditError::InvalidSize(size));
    }
    if size.x > i16::MAX as i32 || size.y > i16::MAX as i32 || size.z > i16::MAX as i32 {
        return Err(WorldEditError::Parse(format!(
            "schematic dimensions {}x{}x{} exceed the 16-bit Sponge limit",
            size.x, size.y, size.z
        )));
    }

    let mut palette = Compound::new();
    for (index, state) in module.palette.iter().enumerate() {
        palette.insert(JavaString::from(state.as_str()), Tag::Int(index as i32));
    }

    let mut block_data = Vec::with_capacity(module.blocks.len());
    for &index in &module.blocks {
        write_varint(&mut block_data, u32::from(index));
    }

    let mut block_entities = Vec::new();
    for (pos, nbt) in &module.block_entities {
        let Tag::Compound(source) = nbt else {
            continue;
        };
        let mut entity = Compound::new();
        for (key, value) in source.iter() {
            entity.insert(key.clone(), value.clone());
        }
        match format {
            SchematicFormat::SpongeV1 => {
                if let Some(Tag::String(id)) = compound_get(source, "Id") {
                    entity.insert(JavaString::from("id"), Tag::String(id.clone()));
                }
                entity.insert(JavaString::from("x"), Tag::Int(pos.x));
                entity.insert(JavaString::from("y"), Tag::Int(pos.y));
                entity.insert(JavaString::from("z"), Tag::Int(pos.z));
            }
            _ => {
                if let Some(Tag::String(id)) = compound_get(source, "id") {
                    entity.insert(JavaString::from("Id"), Tag::String(id.clone()));
                }
                entity.insert(
                    JavaString::from("Pos"),
                    Tag::IntArray(vec![pos.x, pos.y, pos.z]),
                );
                entity.insert(JavaString::from("x"), Tag::Int(pos.x));
                entity.insert(JavaString::from("y"), Tag::Int(pos.y));
                entity.insert(JavaString::from("z"), Tag::Int(pos.z));
            }
        }
        block_entities.push(Tag::Compound(entity));
    }

    let offset = module_offset(module);
    let mut root = Compound::new();
    root.insert(JavaString::from("Version"), Tag::Int(format.version()));
    root.insert(JavaString::from("DataVersion"), Tag::Int(data_version));
    root.insert(JavaString::from("Width"), Tag::Short(size.x as i16));
    root.insert(JavaString::from("Height"), Tag::Short(size.y as i16));
    root.insert(JavaString::from("Length"), Tag::Short(size.z as i16));
    root.insert(
        JavaString::from("Offset"),
        Tag::IntArray(vec![offset.x, offset.y, offset.z]),
    );
    root.insert(
        JavaString::from("PaletteMax"),
        Tag::Int(module.palette.len() as i32),
    );
    root.insert(JavaString::from("Palette"), Tag::Compound(palette));
    root.insert(JavaString::from("BlockData"), Tag::ByteArray(block_data));
    root.insert(JavaString::from("BlockEntities"), Tag::List(block_entities));
    root.insert(JavaString::from("Metadata"), Tag::Compound(Compound::new()));

    let named = NamedTag {
        name: JavaString::from(""),
        tag: Tag::Compound(root),
    };
    let nbt = write_named(&named, Limits::default())
        .map_err(|error| WorldEditError::Parse(format!("cannot encode schematic NBT: {error}")))?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(&nbt)
        .map_err(|error| WorldEditError::Io(error.to_string()))?;
    encoder
        .finish()
        .map_err(|error| WorldEditError::Io(error.to_string()))
}

fn read_sponge(root: &Compound, version: i32) -> Result<(ModularBlock, i32)> {
    let size = required_size(root)?;
    let palette = read_palette(root)?;
    let cells = cell_count(size)?;
    let blocks = read_sponge_block_data(root, size, cells, palette.len())?;
    let mut module = ModularBlock::new("schematic", size);
    module.palette = palette;
    module.blocks = blocks;

    let entities =
        compound_get(root, "BlockEntities").or_else(|| compound_get(root, "TileEntities"));
    if let Some(Tag::List(entities)) = entities {
        for entity in entities {
            let Tag::Compound(entity) = entity else {
                continue;
            };
            let Some(pos) = block_entity_pos(entity) else {
                continue;
            };
            if !inside(size, pos) {
                continue;
            }
            let mut entity = entity.clone();
            let id = match compound_get(&entity, "Id") {
                Some(Tag::String(id)) => Some(id.clone()),
                _ => None,
            };
            if let Some(id) = id
                && !entity.contains_key(&JavaString::from("id"))
            {
                entity.insert(JavaString::from("id"), Tag::String(id));
            }
            module.block_entities.push((pos, Tag::Compound(entity)));
        }
    }

    store_offset(root, &mut module);
    Ok((module, version))
}

fn read_legacy(
    root: &Compound,
    mapper: Option<&dyn LegacyBlockMapper>,
) -> Result<(ModularBlock, i32)> {
    let mapper = mapper.ok_or_else(|| {
        WorldEditError::Parse(
            "legacy .schematic files need a numeric block id mapper; load with \
             load_schematic_with_mapper or read_schematic_with_format_and_mapper"
                .to_owned(),
        )
    })?;
    let size = required_size(root)?;
    let cells = cell_count(size)?;

    let blocks = match compound_get(root, "Blocks") {
        Some(Tag::ByteArray(blocks)) => blocks,
        Some(_) => {
            return Err(WorldEditError::Parse(
                "legacy schematic Blocks must be a byte array".to_owned(),
            ));
        }
        None => {
            return Err(WorldEditError::Parse(
                "legacy schematic has no Blocks array".to_owned(),
            ));
        }
    };
    if blocks.len() != cells {
        return Err(WorldEditError::InvalidSize(size));
    }
    let add_blocks = match compound_get(root, "AddBlocks") {
        Some(Tag::ByteArray(add)) => Some(add.as_slice()),
        Some(_) => {
            return Err(WorldEditError::Parse(
                "legacy schematic AddBlocks must be a byte array".to_owned(),
            ));
        }
        None => None,
    };
    if let Some(add) = add_blocks
        && add.len() != cells.div_ceil(2)
    {
        return Err(WorldEditError::Parse(
            "legacy schematic AddBlocks has the wrong length".to_owned(),
        ));
    }
    let data = match compound_get(root, "Data") {
        Some(Tag::ByteArray(data)) if data.len() == cells => Some((data.as_slice(), false)),
        Some(Tag::ByteArray(data)) if data.len() == cells.div_ceil(2) => {
            Some((data.as_slice(), true))
        }
        Some(Tag::ByteArray(_)) => {
            return Err(WorldEditError::InvalidSize(size));
        }
        Some(_) => {
            return Err(WorldEditError::Parse(
                "legacy schematic Data must be a byte array".to_owned(),
            ));
        }
        None => None,
    };

    let mut palette = vec!["minecraft:air".to_owned()];
    let mut palette_index: HashMap<String, u16> = HashMap::new();
    palette_index.insert("minecraft:air".to_owned(), 0);
    let mut indices = Vec::with_capacity(cells);
    for index in 0..cells {
        let low = u16::from(blocks[index]);
        let extra = add_blocks.map_or(0, |add| {
            let byte = add[index / 2];
            if index % 2 == 0 {
                byte & 0x0f
            } else {
                byte >> 4
            }
        });
        let id = low | (u16::from(extra) << 8);
        let data_value = data.map_or(0, |(data, packed)| {
            let byte = data[if packed { index / 2 } else { index }];
            if packed && index % 2 == 1 {
                byte >> 4
            } else {
                byte & 0x0f
            }
        });
        if id == 0 && data_value == 0 {
            indices.push(0);
            continue;
        }
        let state = mapper.map(id, data_value).ok_or_else(|| {
            WorldEditError::Parse(format!(
                "legacy schematic block id {id}:{data_value} has no mapping"
            ))
        })?;
        let next = if let Some(&known) = palette_index.get(&state) {
            known
        } else {
            if palette.len() > usize::from(u16::MAX) {
                return Err(WorldEditError::PaletteFull);
            }
            let index = palette.len() as u16;
            palette.push(state.clone());
            palette_index.insert(state, index);
            index
        };
        indices.push(next);
    }

    let mut module = ModularBlock::new("schematic", size);
    module.palette = palette;
    module.blocks = indices;

    if let Some(Tag::List(entities)) = compound_get(root, "TileEntities") {
        for entity in entities {
            let Tag::Compound(entity) = entity else {
                continue;
            };
            let Some(pos) = block_entity_pos(entity) else {
                continue;
            };
            if inside(size, pos) {
                module
                    .block_entities
                    .push((pos, Tag::Compound(entity.clone())));
            }
        }
    }

    store_offset(root, &mut module);
    Ok((module, 0))
}

fn read_palette(root: &Compound) -> Result<Vec<String>> {
    let palette_tag = compound_get(root, "Palette")
        .ok_or_else(|| WorldEditError::Parse("schematic has no Palette".to_owned()))?;
    let Tag::Compound(palette_compound) = palette_tag else {
        return Err(WorldEditError::Parse(
            "schematic Palette must be a compound".to_owned(),
        ));
    };
    if palette_compound.is_empty() {
        return Err(WorldEditError::Parse(
            "schematic palette is empty".to_owned(),
        ));
    }

    let mut indexed: Vec<(i32, String)> = Vec::with_capacity(palette_compound.len());
    let mut max_index = -1i32;
    for (key, value) in palette_compound.iter() {
        let index = numeric(value).ok_or_else(|| {
            WorldEditError::Parse("schematic palette index must be a number".to_owned())
        })?;
        if index < 0 {
            return Err(WorldEditError::Parse(format!(
                "negative schematic palette index {index}"
            )));
        }
        if index > i32::from(u16::MAX) {
            return Err(WorldEditError::PaletteFull);
        }
        max_index = max_index.max(index);
        indexed.push((index, key.to_string_lossy()));
    }
    if let Some(max) = compound_get(root, "PaletteMax").and_then(numeric) {
        if max <= 0 {
            return Err(WorldEditError::Parse(
                "schematic PaletteMax must be positive".to_owned(),
            ));
        }
        if max_index > max {
            return Err(WorldEditError::Parse(format!(
                "schematic palette index {max_index} exceeds PaletteMax {max}"
            )));
        }
    }
    let palette_len = (max_index + 1) as usize;
    let mut palette = vec!["minecraft:air".to_owned(); palette_len];
    for (index, state) in indexed {
        palette[index as usize] = state;
    }
    Ok(palette)
}

fn read_sponge_block_data(
    root: &Compound,
    size: IVec3,
    cells: usize,
    palette_len: usize,
) -> Result<Vec<u16>> {
    let block_data = compound_get(root, "BlockData")
        .ok_or_else(|| WorldEditError::Parse("schematic has no BlockData".to_owned()))?;
    match block_data {
        Tag::ByteArray(data) => {
            let mut blocks = Vec::with_capacity(cells);
            let mut cursor = 0usize;
            while cursor < data.len() {
                let index = read_varint(data, &mut cursor)?;
                if index > u32::from(u16::MAX) {
                    return Err(WorldEditError::PaletteFull);
                }
                if index as usize >= palette_len {
                    return Err(WorldEditError::InvalidPaletteIndex(index as u16));
                }
                blocks.push(index as u16);
            }
            if blocks.len() != cells {
                return Err(WorldEditError::InvalidSize(size));
            }
            Ok(blocks)
        }
        Tag::IntArray(data) => {
            if data.len() != cells {
                return Err(WorldEditError::InvalidSize(size));
            }
            let mut blocks = Vec::with_capacity(cells);
            for value in data {
                if *value < 0 || *value > i32::from(u16::MAX) {
                    return Err(WorldEditError::PaletteFull);
                }
                let index = *value as u16;
                if index as usize >= palette_len {
                    return Err(WorldEditError::InvalidPaletteIndex(index));
                }
                blocks.push(index);
            }
            Ok(blocks)
        }
        _ => Err(WorldEditError::Parse(
            "schematic BlockData must be a byte or int array".to_owned(),
        )),
    }
}

fn required_size(root: &Compound) -> Result<IVec3> {
    let width = required_int(root, "Width")?;
    let height = required_int(root, "Height")?;
    let length = required_int(root, "Length")?;
    if width <= 0 || height <= 0 || length <= 0 {
        return Err(WorldEditError::InvalidSize(IVec3::new(
            width, height, length,
        )));
    }
    Ok(IVec3::new(width, height, length))
}

fn cell_count(size: IVec3) -> Result<usize> {
    (size.x as usize)
        .checked_mul(size.y as usize)
        .and_then(|value| value.checked_mul(size.z as usize))
        .ok_or(WorldEditError::InvalidSize(size))
}

fn inside(size: IVec3, pos: IVec3) -> bool {
    pos.x >= 0 && pos.y >= 0 && pos.z >= 0 && pos.x < size.x && pos.y < size.y && pos.z < size.z
}

fn read_root(bytes: &[u8]) -> Result<Compound> {
    let nbt = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut decoder = GzDecoder::new(bytes);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|error| WorldEditError::Parse(format!("invalid gzip data: {error}")))?;
        out
    } else {
        bytes.to_vec()
    };
    let (named, _) = read_named(&nbt, Limits::default())
        .map_err(|error| WorldEditError::Parse(format!("invalid schematic NBT: {error}")))?;
    match named.tag {
        Tag::Compound(root) => Ok(root),
        _ => Err(WorldEditError::Parse(
            "schematic root must be a compound".to_owned(),
        )),
    }
}

fn required_int(compound: &Compound, key: &str) -> Result<i32> {
    compound
        .get(&JavaString::from(key))
        .and_then(numeric)
        .ok_or_else(|| WorldEditError::Parse(format!("schematic has no numeric {key}")))
}

fn numeric(tag: &Tag) -> Option<i32> {
    sunrise_core::nbt::numeric_int(tag)
}

fn compound_get<'a>(compound: &'a Compound, key: &str) -> Option<&'a Tag> {
    compound.get(&JavaString::from(key))
}

fn block_entity_pos(entity: &Compound) -> Option<IVec3> {
    if let Some(Tag::IntArray(pos)) = entity.get(&JavaString::from("Pos"))
        && pos.len() >= 3
    {
        return Some(IVec3::new(pos[0], pos[1], pos[2]));
    }
    let x = entity.get(&JavaString::from("x")).and_then(numeric);
    let y = entity.get(&JavaString::from("y")).and_then(numeric);
    let z = entity.get(&JavaString::from("z")).and_then(numeric);
    match (x, y, z) {
        (Some(x), Some(y), Some(z)) => Some(IVec3::new(x, y, z)),
        _ => None,
    }
}

/// The module's WorldEdit offset, stored under `worldedit.offset` as `x,y,z`.
fn module_offset(module: &ModularBlock) -> IVec3 {
    module
        .tags
        .get("worldedit.offset")
        .and_then(|value| parse_offset(value))
        .unwrap_or(IVec3::ZERO)
}

fn parse_offset(value: &str) -> Option<IVec3> {
    let mut parts = value.split(',');
    let x = parts.next()?.trim().parse().ok()?;
    let y = parts.next()?.trim().parse().ok()?;
    let z = parts.next()?.trim().parse().ok()?;
    Some(IVec3::new(x, y, z))
}

/// Read the WorldEdit offset of either format and store it on the module.
fn store_offset(root: &Compound, module: &mut ModularBlock) {
    let offset = match compound_get(root, "Offset") {
        Some(Tag::IntArray(pos)) if pos.len() >= 3 => IVec3::new(pos[0], pos[1], pos[2]),
        _ => {
            let x = compound_get(root, "WEOffsetX").and_then(numeric);
            let y = compound_get(root, "WEOffsetY").and_then(numeric);
            let z = compound_get(root, "WEOffsetZ").and_then(numeric);
            match (x, y, z) {
                (Some(x), Some(y), Some(z)) => IVec3::new(x, y, z),
                _ => return,
            }
        }
    };
    if offset != IVec3::ZERO {
        module.tags.insert(
            "worldedit.offset".to_owned(),
            format!("{},{},{}", offset.x, offset.y, offset.z),
        );
    }
}

/// Append `value` as a little 7-bit-group varint.
fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(((value & 0x7f) as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Read one varint, rejecting truncation and encodings over five bytes.
fn read_varint(bytes: &[u8], cursor: &mut usize) -> Result<u32> {
    let mut value = 0u32;
    for shift in [0u32, 7, 14, 21, 28] {
        let byte = *bytes
            .get(*cursor)
            .ok_or_else(|| WorldEditError::Parse("truncated schematic BlockData".to_owned()))?;
        *cursor += 1;
        let chunk = u32::from(byte & 0x7f);
        if shift == 28 && chunk > 0x0f {
            return Err(WorldEditError::Parse(
                "schematic BlockData varint overflow".to_owned(),
            ));
        }
        value |= chunk << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(WorldEditError::Parse(
        "schematic BlockData varint is too long".to_owned(),
    ))
}
