//! Schematic format coverage: Sponge v1/v2/v3, legacy `.schematic`, detection,
//! the datafix bridge stub and malformed input.
//!
//! Every fixture is built from the crate's NBT types; no prepared resources or
//! external files are involved.

mod common;

use std::io::Write;

use flate2::{Compression, write::GzEncoder};
use glam::IVec3;
use sunrise_core::nbt::{Compound, JavaString, Limits, NamedTag, Tag, write_named};
use sunrise_worldedit::Nbt;
use sunrise_worldedit::schematic::{
    CURRENT_DATA_VERSION, LegacyBlockMapper, SchematicFormat, detect_schematic_format,
    detect_schematic_format_for_path, load_schematic, load_schematic_with_mapper,
    migrate_schematic_block_entity, read_schematic_with_format, save_schematic, write_schematic,
};
use sunrise_worldedit::{ModularBlock, WorldEditError};

fn compound(entries: impl IntoIterator<Item = (&'static str, Tag)>) -> Compound {
    let mut out = Compound::new();
    for (key, value) in entries {
        out.insert(JavaString::from(key), value);
    }
    out
}

fn string(value: &str) -> Tag {
    Tag::String(JavaString::from(value))
}

fn gzip(root: Compound) -> Vec<u8> {
    let named = NamedTag {
        name: JavaString::from(""),
        tag: Tag::Compound(root),
    };
    let bytes = write_named(&named, Limits::default()).expect("encode fixture");
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&bytes).expect("gzip fixture");
    encoder.finish().expect("finish fixture")
}

fn varints(values: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    for &value in values {
        let mut value = u32::from(value);
        while value >= 0x80 {
            out.push(((value & 0x7f) as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }
    out
}

fn palette(entries: &[(&str, i32)]) -> Tag {
    let mut out = Compound::new();
    for (state, index) in entries {
        out.insert(JavaString::from(*state), Tag::Int(*index));
    }
    Tag::Compound(out)
}

fn sample_module() -> ModularBlock {
    let mut module = ModularBlock::new("formats", IVec3::new(2, 1, 2));
    module
        .set_state(IVec3::new(0, 0, 0), "minecraft:stone")
        .unwrap();
    module
        .set_state(IVec3::new(1, 0, 0), "minecraft:dirt")
        .unwrap();
    module
        .set_state(IVec3::new(0, 0, 1), "minecraft:gold_block")
        .unwrap();
    module
        .set_state(IVec3::new(1, 0, 1), "minecraft:chest[facing=north]")
        .unwrap();
    module.set_block_entity(
        IVec3::new(1, 0, 1),
        common::chest_nbt(IVec3::new(1, 0, 1), "loot"),
    );
    module
}

fn v2_fixture(block_data: Tag) -> Vec<u8> {
    gzip(compound([
        ("Version", Tag::Int(2)),
        ("DataVersion", Tag::Int(3700)),
        ("Width", Tag::Short(2)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(2)),
        ("Offset", Tag::IntArray(vec![3, 4, 5])),
        ("PaletteMax", Tag::Int(3)),
        (
            "Palette",
            palette(&[
                ("minecraft:air", 0),
                ("minecraft:stone", 1),
                ("minecraft:oak_planks", 2),
            ]),
        ),
        ("BlockData", block_data),
        (
            "BlockEntities",
            Tag::List(vec![Tag::Compound(compound([
                ("Id", string("minecraft:chest")),
                ("Pos", Tag::IntArray(vec![1, 0, 1])),
                ("CustomName", string("v2 chest")),
            ]))]),
        ),
    ]))
}

#[test]
fn v3_round_trip_detects_format_and_keeps_offset() {
    let mut module = sample_module();
    module
        .tags
        .insert("worldedit.offset".to_owned(), "7,-2,9".to_owned());

    let saved = save_schematic(&module, 3700).expect("save v3");
    assert_eq!(
        detect_schematic_format(&saved).unwrap(),
        SchematicFormat::SpongeV3
    );
    assert_eq!(
        detect_schematic_format_for_path("build.schem", &saved).unwrap(),
        SchematicFormat::SpongeV3
    );

    let (loaded, version) = load_schematic(&saved).expect("load v3");
    assert_eq!(version, 3);
    assert_eq!(loaded.size, module.size);
    assert_eq!(loaded.palette, module.palette);
    assert_eq!(loaded.blocks, module.blocks);
    assert_eq!(
        loaded.tags.get("worldedit.offset").map(String::as_str),
        Some("7,-2,9")
    );
    assert_eq!(loaded.block_entities.len(), 1);
    assert_eq!(
        common::nbt_get_str(&loaded.block_entities[0].1, "id").as_deref(),
        Some("minecraft:chest")
    );
    assert_eq!(
        common::nbt_get_str(&loaded.block_entities[0].1, "CustomName").as_deref(),
        Some("loot")
    );
}

#[test]
fn v2_fixture_reads_palette_varints_and_pos_block_entities() {
    let bytes = v2_fixture(Tag::ByteArray(varints(&[1, 2, 2, 1])));
    assert_eq!(
        detect_schematic_format(&bytes).unwrap(),
        SchematicFormat::SpongeV2
    );

    let (module, version) = load_schematic(&bytes).expect("load v2");
    assert_eq!(version, 2);
    assert_eq!(module.size, IVec3::new(2, 1, 2));
    assert_eq!(module.palette[1], "minecraft:stone");
    assert_eq!(module.palette[2], "minecraft:oak_planks");
    assert_eq!(module.blocks, vec![1, 2, 2, 1]);
    assert_eq!(
        module.tags.get("worldedit.offset").map(String::as_str),
        Some("3,4,5")
    );
    let (pos, nbt) = &module.block_entities[0];
    assert_eq!(*pos, IVec3::new(1, 0, 1));
    assert_eq!(
        common::nbt_get_str(nbt, "CustomName").as_deref(),
        Some("v2 chest")
    );
}

#[test]
fn v2_fixture_accepts_an_int_block_array() {
    let ints = v2_fixture(Tag::IntArray(vec![1, 2, 2, 1]));
    let (from_int, version) = load_schematic(&ints).expect("load int BlockData");
    assert_eq!(version, 2);
    assert_eq!(from_int.blocks, vec![1, 2, 2, 1]);
}

#[test]
fn v1_fixture_reads_id_xyz_block_entities() {
    let bytes = gzip(compound([
        ("Version", Tag::Int(1)),
        ("Width", Tag::Short(1)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(2)),
        (
            "Palette",
            palette(&[("minecraft:air", 0), ("minecraft:chest", 1)]),
        ),
        ("BlockData", Tag::ByteArray(varints(&[1, 0]))),
        (
            "BlockEntities",
            Tag::List(vec![Tag::Compound(compound([
                ("id", string("minecraft:chest")),
                ("x", Tag::Int(0)),
                ("y", Tag::Int(0)),
                ("z", Tag::Int(0)),
                ("CustomName", string("v1 chest")),
            ]))]),
        ),
    ]));
    assert_eq!(
        detect_schematic_format(&bytes).unwrap(),
        SchematicFormat::SpongeV1
    );

    let (module, version) = load_schematic(&bytes).expect("load v1");
    assert_eq!(version, 1);
    assert_eq!(module.blocks, vec![1, 0]);
    let (pos, nbt) = &module.block_entities[0];
    assert_eq!(*pos, IVec3::ZERO);
    assert_eq!(
        common::nbt_get_str(nbt, "id").as_deref(),
        Some("minecraft:chest")
    );
}

#[test]
fn sponge_v1_and_v2_writers_round_trip_through_the_reader() {
    let module = sample_module();
    for format in [SchematicFormat::SpongeV1, SchematicFormat::SpongeV2] {
        let bytes = write_schematic(&module, format, 3700).expect("write sponge");
        assert_eq!(detect_schematic_format(&bytes).unwrap(), format);
        let (loaded, version) = load_schematic(&bytes).expect("load written sponge");
        assert_eq!(version, format.version());
        assert_eq!(loaded.palette, module.palette);
        assert_eq!(loaded.blocks, module.blocks);
        assert_eq!(loaded.block_entities.len(), 1);
        assert_eq!(
            common::nbt_get_str(&loaded.block_entities[0].1, "id").as_deref(),
            Some("minecraft:chest")
        );
    }
}

struct LegacyIds;

impl LegacyBlockMapper for LegacyIds {
    fn map(&self, id: u16, data: u8) -> Option<String> {
        match (id, data) {
            (1, 0) => Some("minecraft:stone".to_owned()),
            (2, 0) => Some("minecraft:dirt".to_owned()),
            (257, 0) => Some("sunrise:legacy_high_id".to_owned()),
            _ => None,
        }
    }
}

fn legacy_fixture() -> Vec<u8> {
    // 4 cells: stone, high-id block, air, dirt. The high id 257 lives in the
    // AddBlocks nibble array (`low | extra << 8`).
    gzip(compound([
        ("Width", Tag::Short(4)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(1)),
        ("Materials", string("Alpha")),
        ("Blocks", Tag::ByteArray(vec![1, 1, 0, 2])),
        ("AddBlocks", Tag::ByteArray(vec![0x10, 0x00])),
        ("Data", Tag::ByteArray(vec![0x00, 0x00])),
        ("Offset", Tag::IntArray(vec![5, 6, 7])),
        (
            "TileEntities",
            Tag::List(vec![Tag::Compound(compound([
                ("id", string("minecraft:chest")),
                ("x", Tag::Int(1)),
                ("y", Tag::Int(0)),
                ("z", Tag::Int(0)),
                ("CustomName", string("legacy chest")),
            ]))]),
        ),
    ]))
}

#[test]
fn legacy_fixture_requires_a_mapper_and_then_reads_ids_nibbles_and_tile_entities() {
    let bytes = legacy_fixture();
    assert_eq!(
        detect_schematic_format(&bytes).unwrap(),
        SchematicFormat::LegacySchematic
    );

    let error = load_schematic(&bytes).expect_err("legacy needs a mapper");
    assert!(
        matches!(error, WorldEditError::Parse(ref message) if message.contains("mapper")),
        "unexpected error: {error:?}"
    );

    let (module, version) =
        load_schematic_with_mapper(&bytes, Some(&LegacyIds)).expect("load legacy");
    assert_eq!(version, 0);
    assert_eq!(module.size, IVec3::new(4, 1, 1));
    assert_eq!(
        module.palette,
        vec![
            "minecraft:air",
            "minecraft:stone",
            "sunrise:legacy_high_id",
            "minecraft:dirt",
        ]
    );
    assert_eq!(module.blocks, vec![1, 2, 0, 3]);
    assert_eq!(
        module.tags.get("worldedit.offset").map(String::as_str),
        Some("5,6,7")
    );
    let (pos, nbt) = &module.block_entities[0];
    assert_eq!(*pos, IVec3::new(1, 0, 0));
    assert_eq!(
        common::nbt_get_str(nbt, "CustomName").as_deref(),
        Some("legacy chest")
    );
}

#[test]
fn legacy_unknown_ids_and_writes_are_reported() {
    let bytes = gzip(compound([
        ("Width", Tag::Short(1)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(1)),
        ("Blocks", Tag::ByteArray(vec![9])),
        ("Data", Tag::ByteArray(vec![0])),
    ]));
    let error = load_schematic_with_mapper(&bytes, Some(&LegacyIds)).expect_err("id 9 is unmapped");
    assert!(
        matches!(error, WorldEditError::Parse(ref message) if message.contains("9:0")),
        "unexpected error: {error:?}"
    );

    let module = sample_module();
    assert!(matches!(
        write_schematic(&module, SchematicFormat::LegacySchematic, 0),
        Err(WorldEditError::UnsupportedFormat(0))
    ));
}

#[test]
fn corrupt_and_truncated_schematics_are_rejected() {
    assert!(load_schematic(&[]).is_err(), "empty input");
    assert!(load_schematic(b"not an nbt tree").is_err(), "garbage input");
    assert!(
        load_schematic(&[0x1f, 0x8b, 0x00, 0x01]).is_err(),
        "bad gzip stream"
    );

    let saved = save_schematic(&sample_module(), 0).expect("save");
    assert!(
        load_schematic(&saved[..saved.len() / 2]).is_err(),
        "truncated gzip body"
    );

    // A palette index outside the palette is not accepted.
    let palette_out_of_range = v2_fixture(Tag::ByteArray(varints(&[1, 2, 2, 9])));
    let error = load_schematic(&palette_out_of_range).expect_err("palette index 9 is missing");
    assert!(
        matches!(error, WorldEditError::InvalidPaletteIndex(9)),
        "unexpected error: {error:?}"
    );

    // A v2 file whose palette claims fewer entries than it uses.
    let bad_palette_max = gzip(compound([
        ("Version", Tag::Int(2)),
        ("Width", Tag::Short(1)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(1)),
        ("PaletteMax", Tag::Int(1)),
        (
            "Palette",
            palette(&[("minecraft:air", 0), ("minecraft:stone", 2)]),
        ),
        ("BlockData", Tag::ByteArray(varints(&[0]))),
    ]));
    let error = load_schematic(&bad_palette_max).expect_err("PaletteMax too low");
    assert!(
        matches!(error, WorldEditError::Parse(ref message) if message.contains("PaletteMax")),
        "unexpected error: {error:?}"
    );
}

#[test]
fn explicit_format_read_rejects_an_unsupported_sponge_version() {
    let bytes = gzip(compound([
        ("Version", Tag::Int(99)),
        ("Width", Tag::Short(1)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(1)),
        ("Palette", palette(&[("minecraft:air", 0)])),
        ("BlockData", Tag::ByteArray(varints(&[0]))),
    ]));
    assert!(matches!(
        detect_schematic_format(&bytes),
        Err(WorldEditError::UnsupportedFormat(99))
    ));
    assert!(matches!(
        read_schematic_with_format(&bytes, SchematicFormat::SpongeV3),
        Err(WorldEditError::Parse(_))
    ));
}

fn block_entity(custom_name: &str) -> Nbt {
    Tag::Compound(compound([
        ("id", string("minecraft:chest")),
        ("x", Tag::Int(0)),
        ("y", Tag::Int(0)),
        ("z", Tag::Int(0)),
        ("CustomName", string(custom_name)),
    ]))
}

#[test]
fn datafix_bridge_passes_current_versions_and_reports_mismatches() {
    let nbt = block_entity("current");
    let fixed = migrate_schematic_block_entity(CURRENT_DATA_VERSION, nbt.clone())
        .expect("current DataVersion round-trips");
    assert_eq!(fixed, nbt);

    let future = CURRENT_DATA_VERSION + 1;
    let error = migrate_schematic_block_entity(future, nbt.clone()).expect_err("future version");
    assert!(
        matches!(error, WorldEditError::Parse(ref message) if message.contains(&future.to_string())),
        "unexpected error: {error:?}"
    );

    let old = CURRENT_DATA_VERSION - 1;
    assert_eq!(
        migrate_schematic_block_entity(old, nbt),
        Err(WorldEditError::UnsupportedFormat(old as u32))
    );
}

#[test]
fn palette_edge_cases_keep_holes_and_missing_indices_fill_with_air() {
    // Palette indices 0 and 2 with no entry for 1: index 1 is the air hole.
    let bytes = gzip(compound([
        ("Version", Tag::Int(3)),
        ("Width", Tag::Short(2)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(1)),
        (
            "Palette",
            palette(&[("minecraft:stone", 0), ("minecraft:dirt", 2)]),
        ),
        ("BlockData", Tag::ByteArray(varints(&[0, 2]))),
    ]));
    let (module, _) = load_schematic(&bytes).expect("load sparse palette");
    assert_eq!(module.palette.len(), 3);
    assert_eq!(module.palette[1], "minecraft:air");
    assert_eq!(module.palette[2], "minecraft:dirt");

    let empty_palette = gzip(compound([
        ("Version", Tag::Int(3)),
        ("Width", Tag::Short(1)),
        ("Height", Tag::Short(1)),
        ("Length", Tag::Short(1)),
        ("Palette", Tag::Compound(Compound::new())),
        ("BlockData", Tag::ByteArray(vec![0])),
    ]));
    assert!(load_schematic(&empty_palette).is_err());
}
