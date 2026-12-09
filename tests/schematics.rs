//! Sponge schematic import/export, compressed modules and configuration.

mod common;

use std::io::Read;

use flate2::read::GzDecoder;
use glam::IVec3;
use sunrise_core::nbt::{JavaString, Limits, Tag, numeric_int, read_named};
use sunrise_worldedit::config::WorldEditConfig;
use sunrise_worldedit::modules::encode_module_compressed;
use sunrise_worldedit::schematic::{SCHEMATIC_VERSION, load_schematic, save_schematic};
use sunrise_worldedit::*;

fn sample_module(name: &str) -> ModularBlock {
    let mut module = ModularBlock::new(name, IVec3::new(2, 1, 2));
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

fn gunzip(bytes: &[u8]) -> Vec<u8> {
    let mut decoder = GzDecoder::new(bytes);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).expect("gunzip");
    out
}

#[test]
fn schematic_round_trip_keeps_states_cells_entities_and_data_version() {
    let module = sample_module("round");
    let saved = save_schematic(&module, 3700).expect("save schematic");

    assert_eq!(
        &saved[..2],
        &[0x1f, 0x8b],
        "the writer must emit a gzip stream"
    );

    let (loaded, version) = load_schematic(&saved).expect("load gzip schematic");
    assert_eq!(version, SCHEMATIC_VERSION);
    assert_eq!(loaded.size, module.size);
    assert_eq!(loaded.palette, module.palette);
    assert_eq!(loaded.blocks, module.blocks);
    assert_eq!(loaded.block_entities.len(), 1);
    let (pos, nbt) = &loaded.block_entities[0];
    assert_eq!(*pos, IVec3::new(1, 0, 1));
    assert_eq!(
        common::nbt_get_str(nbt, "id").as_deref(),
        Some("minecraft:chest")
    );

    // The reader also accepts the raw NBT body.
    let raw = gunzip(&saved);
    let (from_raw, raw_version) = load_schematic(&raw).expect("load raw schematic");
    assert_eq!(raw_version, SCHEMATIC_VERSION);
    assert_eq!(from_raw.size, module.size);
    assert_eq!(from_raw.blocks, module.blocks);

    // DataVersion is written into the root compound.
    let (named, _) = read_named(&raw, Limits::default()).expect("parse schematic NBT");
    let Tag::Compound(root) = named.tag else {
        panic!("schematic root must be a compound");
    };
    let data_version = root
        .get(&JavaString::from("DataVersion"))
        .and_then(numeric_int);
    assert_eq!(data_version, Some(3700));
}

#[test]
fn schematic_preserves_palette_indices_and_yzx_order() {
    let module = sample_module("order");
    // Palette starts with air, then the states in insertion order. The dense
    // cell array is x-fastest, then z, then y.
    assert_eq!(module.blocks, vec![1, 2, 3, 4]);

    let saved = save_schematic(&module, 0).expect("save");
    let (loaded, _) = load_schematic(&saved).expect("load");

    assert_eq!(loaded.palette, module.palette);
    assert_eq!(
        loaded.blocks,
        vec![1, 2, 3, 4],
        "YZX dense order and palette indices must survive"
    );
    assert_eq!(loaded.palette[1], "minecraft:stone");
    assert_eq!(loaded.palette[2], "minecraft:dirt");
    assert_eq!(loaded.palette[3], "minecraft:gold_block");
    assert_eq!(loaded.palette[4], "minecraft:chest[facing=north]");
}

#[test]
fn corrupt_and_truncated_schematics_are_rejected() {
    assert!(load_schematic(&[]).is_err(), "empty input");
    assert!(load_schematic(b"not an nbt tree").is_err(), "garbage input");
    assert!(
        load_schematic(&[0x1f, 0x8b, 0x00, 0x01]).is_err(),
        "bad gzip stream"
    );

    let saved = save_schematic(&sample_module("cut"), 0).expect("save");
    assert!(
        load_schematic(&saved[..saved.len() / 2]).is_err(),
        "a truncated gzip body must fail"
    );

    let mut wrong_magic = saved;
    wrong_magic[0] = 0;
    assert!(
        load_schematic(&wrong_magic).is_err(),
        "a broken gzip header must not silently parse as raw NBT"
    );
}

#[test]
fn module_library_saves_loads_lists_and_deletes_schematics() {
    let dir = tempfile::tempdir().expect("tempdir");
    let library = ModuleLibrary::new(dir.path());
    let module = sample_module("hut");

    let path = library.save_schematic(&module, 0).expect("save_schematic");
    assert_eq!(path, library.schematic_path("hut"));
    assert!(path.exists(), "missing {}", path.display());

    let loaded = library.load_schematic("hut").expect("load_schematic");
    assert_eq!(loaded.name, "hut");
    assert_eq!(loaded.size, module.size);
    assert_eq!(loaded.blocks, module.blocks);

    let list = library.list().expect("list");
    assert_eq!(list, vec!["hut".to_owned()]);

    assert!(library.delete("hut").expect("delete"));
    assert!(!path.exists(), "delete removes the .schem file");
    assert!(library.list().expect("list after delete").is_empty());
    assert!(
        library.load_schematic("hut").is_err(),
        "a deleted schematic no longer loads"
    );
}

#[test]
fn compressed_module_round_trips_with_the_szez_magic() {
    let mut module = sample_module("packed");
    module.tags.insert("author".to_owned(), "test".to_owned());

    let bytes = encode_module_compressed(&module).expect("encode compressed");
    assert_eq!(&bytes[..4], b"SWEZ", "compressed modules start with SWEZ");
    let decoded = decode_module(&bytes).expect("decode compressed");
    assert_eq!(decoded, module);

    let dir = tempfile::tempdir().expect("tempdir");
    let library = ModuleLibrary::new(dir.path());
    let path = library.save_compressed(&module).expect("save_compressed");
    let on_disk = std::fs::read(&path).expect("read module file");
    assert_eq!(&on_disk[..4], b"SWEZ");

    // A fresh library must decode the file rather than reuse the cache.
    let fresh = ModuleLibrary::new(dir.path());
    let loaded = fresh.load("packed").expect("load compressed");
    assert_eq!(&*loaded, &module);
}

#[test]
fn config_defaults_round_trip_and_clamp_out_of_range_values() {
    let config = WorldEditConfig::default();
    assert_eq!(config.modules_dir, std::path::PathBuf::from("modules"));
    assert_eq!(config.wand_item, "minecraft:wooden_axe");
    assert_eq!(config.history_limit, 64);
    assert_eq!(config.max_volume, None);
    assert_eq!(config.budget_per_tick, 8192);
    assert_eq!(config.particle_interval, 8);
    assert_eq!(config.default_expand, 10);
    assert!(!config.fast);
    assert!(config.permissions.is_empty());

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("worldedit.toml");
    let mut saved = config.clone();
    saved.particle_interval = 7;
    saved.max_volume = Some(1234);
    saved.permissions.insert(
        "*".to_owned(),
        vec!["sunrise.worldedit.set".to_owned(), "*".to_owned()],
    );
    saved.save(&path).expect("save config");
    let loaded = WorldEditConfig::load(&path).expect("load config");
    assert_eq!(loaded.particle_interval, 7);
    assert_eq!(loaded.max_volume, Some(1234));
    assert_eq!(loaded.wand_item, saved.wand_item);
    assert_eq!(loaded.permissions, saved.permissions);

    let low = WorldEditConfig {
        particle_interval: 1,
        ..WorldEditConfig::default()
    };
    let text = toml::to_string(&low).expect("serialize");
    assert_eq!(
        WorldEditConfig::from_toml(&text)
            .expect("parse low")
            .particle_interval,
        5,
        "particle_interval clamps up to 5"
    );

    let high = WorldEditConfig {
        particle_interval: 100,
        ..WorldEditConfig::default()
    };
    let text = toml::to_string(&high).expect("serialize");
    assert_eq!(
        WorldEditConfig::from_toml(&text)
            .expect("parse high")
            .particle_interval,
        10,
        "particle_interval clamps down to 10"
    );

    let zero = WorldEditConfig {
        max_volume: Some(0),
        ..WorldEditConfig::default()
    };
    let text = toml::to_string(&zero).expect("serialize");
    assert_eq!(
        WorldEditConfig::from_toml(&text)
            .expect("parse zero")
            .max_volume,
        None,
        "max_volume = 0 means unlimited"
    );
}

#[test]
fn config_permissions_deserialize_from_toml() {
    let text = r#"
modules_dir = "modules"
wand_item = "minecraft:wooden_axe"
history_limit = 64
budget_per_tick = 8192
particle_interval = 8
default_expand = 10
fast = false

[permissions]
"*" = ["sunrise.worldedit.set", "*"]
alice = ["sunrise.worldedit.copy"]
"#;
    let config = WorldEditConfig::from_toml(text).expect("parse config with permissions");
    assert_eq!(config.permissions.len(), 2);
    assert_eq!(
        config.permissions["*"],
        vec!["sunrise.worldedit.set".to_owned(), "*".to_owned()]
    );
    assert_eq!(
        config.permissions["alice"],
        vec!["sunrise.worldedit.copy".to_owned()]
    );
}
