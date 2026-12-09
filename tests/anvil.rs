//! Reading a real solo `.mca` region: chunk import, clipping and mount errors.

mod common;

use std::fs;

use glam::IVec3;
use sunrise_core::{
    nbt::{JavaString, Limits, NamedTag, Tag},
    position::ChunkPos,
};
use sunrise_world::{
    chunk::{BlockProperties, BlockState, PalettedContainer},
    compression::Compression,
    region::{ChunkRecord, RegionWriter},
};
use sunrise_worldedit::anvil_import::clip_selection;
use sunrise_worldedit::*;

/// A saved block-state palette entry in the form `sunrise-world` persists
/// (`{id: "...", properties: {...}}`).
fn palette_entry(name: &str, props: &[(&str, &str)]) -> Tag {
    let mut state = BlockState {
        name: name.to_owned(),
        properties: BlockProperties::new(),
    };
    for (key, value) in props {
        state
            .properties
            .insert((*key).to_owned(), (*value).to_owned());
    }
    state.to_nbt()
}

/// Dense section index: x fastest, then z, then y.
fn section_index(x: usize, y: usize, z: usize) -> usize {
    (y * 16 + z) * 16 + x
}

/// Build a chunk NBT root with one section at `section_y` that holds stone at
/// `(0, 0, 0)`, stairs at `(1, 0, 0)` and a chest block entity at `(3, 0, 3)`.
fn chunk_nbt(section_y: i8) -> NamedTag {
    let air = palette_entry("minecraft:air", &[]);
    let stone = palette_entry("minecraft:stone", &[]);
    let stairs = palette_entry(
        "minecraft:oak_stairs",
        &[
            ("facing", "north"),
            ("half", "bottom"),
            ("shape", "straight"),
        ],
    );

    let mut container = PalettedContainer::uniform(air, 4096, 4).expect("uniform container");
    container
        .set(section_index(0, 0, 0), stone)
        .expect("set stone");
    container
        .set(section_index(1, 0, 0), stairs)
        .expect("set stairs");
    container
        .set(
            section_index(3, 0, 3),
            palette_entry("minecraft:chest", &[("facing", "north")]),
        )
        .expect("set chest");

    let section = Tag::compound([
        ("Y", Tag::Byte(section_y)),
        ("block_states", container.to_nbt()),
    ]);

    let chest = Tag::compound([
        ("id", Tag::String(JavaString::from("minecraft:chest"))),
        ("x", Tag::Int(3)),
        ("y", Tag::Int(i32::from(section_y) * 16)),
        ("z", Tag::Int(3)),
        ("CustomName", Tag::String(JavaString::from("loot"))),
    ]);

    let root = Tag::compound([
        ("DataVersion", Tag::Int(sunrise_world::DATA_VERSION)),
        ("Status", Tag::String(JavaString::from("minecraft:full"))),
        ("xPos", Tag::Int(0)),
        ("zPos", Tag::Int(0)),
        ("yPos", Tag::Int(-4)),
        ("sections", Tag::List(vec![section])),
        ("block_entities", Tag::List(vec![chest])),
    ]);

    NamedTag {
        name: JavaString::from(""),
        tag: root,
    }
}

/// Write `dir/region/r.0.0.mca` holding chunk `(0, 0)`.
fn write_solo_world(dir: &std::path::Path, section_y: i8) {
    let region = dir.join("region");
    fs::create_dir_all(&region).expect("region dir");
    let path = region.join("r.0.0.mca");
    let record = ChunkRecord::from_nbt(
        &chunk_nbt(section_y),
        Compression::Zlib,
        0,
        Limits::default(),
    )
    .expect("chunk record");

    let mut writer = RegionWriter::create(&path).expect("region writer");
    writer
        .write(ChunkPos::new(0, 0), &record)
        .expect("write chunk");
    writer.finish().expect("finish region");
    assert!(path.exists(), "region file written");
}

#[test]
fn mount_rejects_a_directory_without_a_region_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    let err = SoloWorld::mount("broken", dir.path()).expect_err("no region directory");
    assert!(matches!(err, WorldEditError::NotFound(_)), "got {err:?}");

    let missing = dir.path().join("does-not-exist");
    assert!(SoloWorld::mount("missing", &missing).is_err());
}

#[test]
fn mount_accepts_a_directory_with_a_region_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::create_dir(dir.path().join("region")).expect("region dir");
    let world = SoloWorld::mount("solo", dir.path()).expect("mount");
    assert_eq!(world.name, "solo");
    assert_eq!(world.path, dir.path());
}

#[test]
fn read_chunk_returns_the_blocks_and_block_entities() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_solo_world(dir.path(), 0);
    let world = SoloWorld::mount("solo", dir.path()).expect("mount");

    let imported = read_chunk(&world, (0, 0)).expect("read chunk");
    assert_eq!(imported.chunk, (0, 0));
    assert!(imported.height > 0, "a section contributes to the height");
    assert!(imported.min_y <= 0);

    let stone = imported.state(IVec3::new(0, 0, 0)).expect("stone state");
    assert_eq!(common::state_name(stone), "minecraft:stone");

    let stairs = imported.state(IVec3::new(1, 0, 0)).expect("stairs state");
    assert_eq!(common::state_name(stairs), "minecraft:oak_stairs");
    assert!(stairs.contains("facing=north"), "stairs were {stairs}");

    let empty = imported.state(IVec3::new(2, 0, 0));
    assert!(
        empty.is_none() || common::is_air(empty.unwrap()),
        "an untouched cell is air, got {empty:?}"
    );

    assert_eq!(imported.block_entities.len(), 1);
    let (pos, tag) = &imported.block_entities[0];
    assert_eq!(*pos, IVec3::new(3, 0, 3));
    assert_eq!(
        common::nbt_get_str(tag, "id").as_deref(),
        Some("minecraft:chest")
    );
}

#[test]
fn read_chunk_reports_a_missing_chunk() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_solo_world(dir.path(), 0);
    let world = SoloWorld::mount("solo", dir.path()).expect("mount");
    assert!(
        read_chunk(&world, (5, 5)).is_err(),
        "unwritten chunk must fail"
    );
}

#[test]
fn clip_chunk_trims_to_the_non_air_content() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_solo_world(dir.path(), 0);
    let world = SoloWorld::mount("solo", dir.path()).expect("mount");

    let module = clip_chunk(&world, (0, 0), "whole", true).expect("clip chunk");
    assert_eq!(module.name, "whole");
    assert!(module.cell_count() > 0, "clipped module should hold blocks");
    assert!(module.size.x <= 16 && module.size.z <= 16);
    // Trimming removes the air border, so the structure starts at the content.
    assert_eq!(
        module.state_at(IVec3::ZERO).map(common::state_name),
        Some("minecraft:stone")
    );
    assert!(
        !module.block_entities.is_empty(),
        "the chest is clipped too"
    );
}

#[test]
fn clip_selection_keeps_the_requested_box() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_solo_world(dir.path(), 0);
    let world = SoloWorld::mount("solo", dir.path()).expect("mount");
    let selection = CuboidSelection::new("solo", IVec3::ZERO, IVec3::new(1, 0, 0));

    let module = clip_selection(&world, &selection, "slice", false).expect("clip selection");
    assert_eq!(module.size, IVec3::new(2, 1, 1));
    assert_eq!(
        module.state_at(IVec3::ZERO).map(common::state_name),
        Some("minecraft:stone")
    );
    assert_eq!(
        module.state_at(IVec3::new(1, 0, 0)).map(common::state_name),
        Some("minecraft:oak_stairs")
    );
}
