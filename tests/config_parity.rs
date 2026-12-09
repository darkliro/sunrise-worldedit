//! Configuration parity: old files keep working and the new capability fields
//! feed `capabilities`/`block_allowed`.

use std::path::PathBuf;

use sunrise_worldedit::config::WorldEditConfig;

const OLD_TOML: &str = r#"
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

#[test]
fn defaults_include_every_new_field() {
    let config = WorldEditConfig::default();
    assert_eq!(config.max_entities, None);
    assert_eq!(config.snapshot_dir, PathBuf::from("snapshots"));
    assert_eq!(config.snapshot_limit, 64);
    assert_eq!(config.chunk_load_timeout_ticks, 200);
    assert!(config.section_batching);
    assert!(config.cui);
    assert!(!config.scripting);
    assert_eq!(config.script_timeout_ms, 250);
    assert!(config.allowed_blocks.is_empty());
    assert!(config.disallowed_blocks.is_empty());
    assert_eq!(config.default_selector, "cuboid");
    assert_eq!(config.protection, "none");
    assert!(config.permissions.is_empty());
}

#[test]
fn old_toml_without_new_fields_uses_defaults_and_keeps_permissions() {
    let config = WorldEditConfig::from_toml(OLD_TOML).expect("parse old config");
    assert_eq!(config.wand_item, "minecraft:wooden_axe");
    assert_eq!(config.max_volume, None);
    assert_eq!(config.max_entities, None);
    assert_eq!(config.snapshot_dir, PathBuf::from("snapshots"));
    assert_eq!(config.snapshot_limit, 64);
    assert_eq!(config.chunk_load_timeout_ticks, 200);
    assert!(config.section_batching);
    assert!(config.cui);
    assert!(!config.scripting);
    assert_eq!(config.script_timeout_ms, 250);
    assert!(config.allowed_blocks.is_empty());
    assert!(config.disallowed_blocks.is_empty());
    assert_eq!(config.default_selector, "cuboid");
    assert_eq!(config.protection, "none");
    assert_eq!(
        config.permissions["*"],
        vec!["sunrise.worldedit.set".to_owned(), "*".to_owned()]
    );
    assert_eq!(
        config.permissions["alice"],
        vec!["sunrise.worldedit.copy".to_owned()]
    );
}

#[test]
fn new_fields_round_trip_through_toml() {
    let source = r#"
modules_dir = "modules"
wand_item = "minecraft:wooden_axe"
history_limit = 64
max_volume = 1000
budget_per_tick = 8192
particle_interval = 8
default_expand = 10
fast = false
max_entities = 32
snapshot_dir = "worldedit/snaps"
snapshot_limit = 7
chunk_load_timeout_ticks = 40
section_batching = false
cui = false
scripting = true
script_timeout_ms = 1500
allowed_blocks = ["stone", "minecraft:*_log"]
disallowed_blocks = ["bedrock"]
default_selector = "sphere"
protection = "claims"

[permissions]
bob = ["sunrise.worldedit.region.set"]
"#;
    let config = WorldEditConfig::from_toml(source).expect("parse new config");
    let text = toml::to_string(&config).expect("serialize config");
    let again = WorldEditConfig::from_toml(&text).expect("reparse config");
    assert_eq!(again.max_entities, Some(32));
    assert_eq!(again.snapshot_dir, PathBuf::from("worldedit/snaps"));
    assert_eq!(again.snapshot_limit, 7);
    assert_eq!(again.chunk_load_timeout_ticks, 40);
    assert!(!again.section_batching);
    assert!(!again.cui);
    assert!(again.scripting);
    assert_eq!(again.script_timeout_ms, 1500);
    assert_eq!(
        again.allowed_blocks,
        vec!["stone".to_owned(), "minecraft:*_log".to_owned()]
    );
    assert_eq!(again.disallowed_blocks, vec!["bedrock".to_owned()]);
    assert_eq!(again.default_selector, "sphere");
    assert_eq!(again.protection, "claims");
    assert_eq!(again.permissions, config.permissions);
}

#[test]
fn validation_clamps_limits_and_normalizes_the_selector() {
    let text = r#"
modules_dir = "modules"
wand_item = "minecraft:wooden_axe"
history_limit = 64
budget_per_tick = 8192
particle_interval = 8
default_expand = 10
fast = false
snapshot_limit = 0
chunk_load_timeout_ticks = 0
script_timeout_ms = 0
default_selector = "  SPHERE "
"#;
    let config = WorldEditConfig::from_toml(text).expect("parse clamped config");
    assert_eq!(config.snapshot_limit, 1);
    assert_eq!(config.chunk_load_timeout_ticks, 1);
    assert_eq!(config.script_timeout_ms, 1);
    assert_eq!(config.default_selector, "sphere");

    let huge = text
        .replace("script_timeout_ms = 0", "script_timeout_ms = 999999")
        .replace(
            "default_selector = \"  SPHERE \"",
            "default_selector = \"cone\"",
        );
    let config = WorldEditConfig::from_toml(&huge).expect("parse huge timeout");
    assert_eq!(config.script_timeout_ms, 60_000);
    assert_eq!(config.default_selector, "cuboid");
}

#[test]
fn block_allow_and_deny_lists_normalize_names_and_prefer_denial() {
    let unrestricted = WorldEditConfig::default();
    assert!(unrestricted.block_allowed("stone"));
    assert!(unrestricted.block_allowed("mod:custom_block[axis=y]"));

    let allow = WorldEditConfig {
        allowed_blocks: vec!["stone".to_owned(), "minecraft:oak_log".to_owned()],
        ..WorldEditConfig::default()
    };
    assert!(allow.block_allowed("minecraft:stone"));
    assert!(allow.block_allowed("STONE"));
    assert!(allow.block_allowed("oak_log[axis=y]"));
    assert!(!allow.block_allowed("dirt"));

    let deny_wins = WorldEditConfig {
        allowed_blocks: vec!["*".to_owned()],
        disallowed_blocks: vec!["minecraft:bedrock".to_owned()],
        ..WorldEditConfig::default()
    };
    assert!(deny_wins.block_allowed("minecraft:stone"));
    assert!(!deny_wins.block_allowed("bedrock"));
    assert!(!deny_wins.block_allowed("minecraft:bedrock"));

    let namespace = WorldEditConfig {
        allowed_blocks: vec!["minecraft:*".to_owned()],
        ..WorldEditConfig::default()
    };
    assert!(namespace.block_allowed("minecraft:dirt"));
    assert!(namespace.block_allowed("redstone_wire"));
    assert!(!namespace.block_allowed("mod:dirt"));

    let deny_all = WorldEditConfig {
        allowed_blocks: vec!["*".to_owned()],
        disallowed_blocks: vec!["*".to_owned()],
        ..WorldEditConfig::default()
    };
    assert!(!deny_all.block_allowed("minecraft:stone"));
    assert!(!deny_all.block_allowed("mod:anything"));
}

#[test]
fn capabilities_follow_the_configured_families() {
    let defaults = WorldEditConfig::default().capabilities();
    assert!(defaults.blocks);
    assert!(!defaults.entities);
    assert!(defaults.biomes);
    assert!(defaults.chunk_loading);
    assert!(defaults.batched_writes);
    assert!(defaults.snapshots);
    assert!(defaults.cui);
    assert!(!defaults.scripting);

    let configured = WorldEditConfig {
        max_entities: Some(16),
        section_batching: false,
        cui: false,
        scripting: true,
        ..WorldEditConfig::default()
    }
    .capabilities();
    assert!(configured.blocks);
    assert!(configured.entities);
    assert!(!configured.batched_writes);
    assert!(!configured.cui);
    assert!(configured.scripting);

    let disabled = WorldEditConfig {
        snapshot_limit: 0,
        chunk_load_timeout_ticks: 0,
        ..WorldEditConfig::default()
    }
    .capabilities();
    assert!(!disabled.snapshots);
    assert!(!disabled.chunk_loading);
}
