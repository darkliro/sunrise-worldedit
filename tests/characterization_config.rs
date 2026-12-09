//! Characterization tests for configuration defaults and service wiring.
//!
//! Complements `schematics.rs` (which already covers TOML clamping and the
//! permissions map): these pin how a `WorldEditConfig` reaches a live
//! `WorldEditService`, exact permission errors, and one known unwired field.

mod common;

use glam::IVec3;
use sunrise_worldedit::config::WorldEditConfig;
use sunrise_worldedit::*;

fn exec(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> Result<CommandResponse> {
    let mut sink: Vec<String> = Vec::new();
    service.execute("alice", command, &AllowAll, world, &mut sink)
}

fn exec_ok(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> CommandResponse {
    exec(service, world, command).unwrap_or_else(|e| panic!("command {command:?} failed: {e}"))
}

#[test]
fn missing_config_file_returns_the_documented_defaults() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("does-not-exist.toml");
    let config = WorldEditConfig::load(&missing).expect("load missing config");

    assert_eq!(config.modules_dir, std::path::PathBuf::from("modules"));
    assert_eq!(config.wand_item, "minecraft:wooden_axe");
    assert_eq!(config.history_limit, 64);
    assert_eq!(config.max_volume, None);
    assert_eq!(config.budget_per_tick, 8192);
    assert_eq!(config.particle_interval, 8);
    assert_eq!(config.default_expand, 10);
    assert!(!config.fast);
    assert!(config.permissions.is_empty());
}

#[test]
fn from_toml_reads_permissions_and_the_optional_volume_limit() {
    let text = r#"
modules_dir = "custom-modules"
wand_item = "minecraft:stick"
history_limit = 7
max_volume = 512
budget_per_tick = 32
particle_interval = 6
default_expand = 4
fast = true

[permissions]
"*" = ["sunrise.worldedit.selection"]
alice = ["sunrise.worldedit.set", "sunrise.worldedit.copy"]
"#;
    let config = WorldEditConfig::from_toml(text).expect("parse complete config");
    assert_eq!(
        config.modules_dir,
        std::path::PathBuf::from("custom-modules")
    );
    assert_eq!(config.wand_item, "minecraft:stick");
    assert_eq!(config.history_limit, 7);
    assert_eq!(config.max_volume, Some(512));
    assert_eq!(config.budget_per_tick, 32);
    assert_eq!(config.particle_interval, 6);
    assert_eq!(config.default_expand, 4);
    assert!(config.fast);
    assert_eq!(config.permissions.len(), 2);
    assert_eq!(
        config.permissions["alice"],
        vec![
            "sunrise.worldedit.set".to_owned(),
            "sunrise.worldedit.copy".to_owned(),
        ]
    );
}

#[test]
fn incomplete_or_invalid_toml_is_a_parse_error() {
    for text in ["", "modules_dir = 3", "unknown_field = true"] {
        match WorldEditConfig::from_toml(text) {
            Err(WorldEditError::Parse(message)) => {
                assert!(!message.is_empty(), "the parse error should carry a reason");
            }
            other => panic!("{text:?} should be a parse error, got {other:?}"),
        }
    }
}

#[test]
fn validation_clamps_history_budget_and_particle_values() {
    let raw = WorldEditConfig {
        history_limit: 0,
        budget_per_tick: 0,
        particle_interval: 1,
        max_volume: Some(0),
        ..WorldEditConfig::default()
    };
    let text = toml::to_string(&raw).expect("serialize low values");
    let parsed = WorldEditConfig::from_toml(&text).expect("parse low values");
    assert_eq!(parsed.history_limit, 1);
    assert_eq!(parsed.budget_per_tick, 1);
    assert_eq!(parsed.particle_interval, 5);
    assert_eq!(parsed.max_volume, None, "0 means unlimited");

    let high = WorldEditConfig {
        particle_interval: 99,
        ..WorldEditConfig::default()
    };
    let text = toml::to_string(&high).expect("serialize high interval");
    assert_eq!(
        WorldEditConfig::from_toml(&text)
            .expect("parse high interval")
            .particle_interval,
        10
    );
}

#[test]
fn save_load_round_trip_preserves_permissions_and_creates_parents() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nested/config/worldedit.toml");
    let mut config = WorldEditConfig {
        modules_dir: dir.path().join("modules"),
        max_volume: Some(2048),
        ..WorldEditConfig::default()
    };
    config
        .permissions
        .insert("*".to_owned(), vec!["*".to_owned()]);
    config
        .permissions
        .insert("alice".to_owned(), vec!["sunrise.worldedit.set".to_owned()]);

    config.save(&path).expect("save nested config");
    assert!(path.exists(), "save creates parent directories");
    assert!(
        !path.with_extension("toml.tmp").exists(),
        "the temporary sibling is renamed away"
    );

    let loaded = WorldEditConfig::load(&path).expect("load config");
    assert_eq!(loaded.modules_dir, config.modules_dir);
    assert_eq!(loaded.max_volume, Some(2048));
    assert_eq!(loaded.permissions, config.permissions);
}

#[test]
fn service_with_config_applies_limits_defaults_and_visuals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = WorldEditConfig {
        modules_dir: dir.path().join("modules"),
        wand_item: "minecraft:stick".to_owned(),
        max_volume: Some(4),
        budget_per_tick: 2,
        particle_interval: 6,
        default_expand: 3,
        fast: true,
        ..WorldEditConfig::default()
    };
    let mut service = WorldEditService::with_config(config.clone());
    assert_eq!(service.config.history_limit, config.history_limit);
    assert_eq!(service.limit, Some(4));
    assert_eq!(service.engine.max_volume, Some(4));
    assert!(service.fast);
    assert_eq!(service.default_expand, 3);
    assert_eq!(service.wand_item, "minecraft:stick");
    assert_eq!(service.visuals.interval_ticks, 6);
    assert_eq!(service.modules.root(), dir.path().join("modules"));

    let mut world = MemoryWorld::new(common::WORLD);
    service.set_selection("alice", common::selection(IVec3::ZERO, IVec3::ZERO));
    common::fill_air(&mut world, &common::selection(IVec3::ZERO, IVec3::ZERO));

    // No explicit direction: the configured default_expand (3) applies.
    exec_ok(&mut service, &mut world, "//expand");
    let expanded = service.selection("alice").expect("selection").clone();
    assert_eq!(expanded.min(), IVec3::splat(-3));
    assert_eq!(expanded.max(), IVec3::splat(3));

    match exec(&mut service, &mut world, "//set stone") {
        Err(WorldEditError::LimitExceeded { volume, limit }) => {
            assert_eq!((volume, limit), (343, 4));
        }
        other => panic!("expected LimitExceeded, got {other:?}"),
    }

    assert_eq!(
        exec_ok(&mut service, &mut world, "//limit 2").messages,
        vec!["Volume limit set to 2 blocks"]
    );
    assert_eq!(service.limit, Some(2));
    assert_eq!(service.engine.max_volume, Some(2));
    assert_eq!(
        exec_ok(&mut service, &mut world, "//limit 0").messages,
        vec!["Volume limit disabled"]
    );
    assert_eq!(service.limit, None);
    assert_eq!(service.config.max_volume, None);
    assert_eq!(service.engine.max_volume, None);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//fast").messages,
        vec!["Fast mode disabled"]
    );
    assert!(!service.fast);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//wand").messages,
        vec!["Given the WorldEdit wand (wooden axe)"]
    );
    assert_eq!(service.wands["alice"].item_id, "minecraft:stick");
}

#[test]
fn config_fast_mode_runs_a_job_larger_than_the_tick_budget_synchronously() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = WorldEditConfig {
        modules_dir: dir.path().to_path_buf(),
        budget_per_tick: 1,
        fast: true,
        ..WorldEditConfig::default()
    };
    let mut service = WorldEditService::with_config(config);
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection);

    let response = exec_ok(&mut service, &mut world, "//set stone");
    assert_eq!(response.messages, vec!["2 blocks changed"]);
    assert!(service.pending.is_empty(), "fast mode never queues");
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 1);
    assert!(common::is_filled(&world, IVec3::ZERO));
    assert!(common::is_filled(&world, IVec3::new(1, 0, 0)));
}

#[test]
fn config_history_limit_is_not_applied_to_session_stores() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = WorldEditConfig {
        modules_dir: dir.path().to_path_buf(),
        history_limit: 2,
        ..WorldEditConfig::default()
    };
    let mut service = WorldEditService::with_config(config);

    assert_eq!(service.config.history_limit, 2);
    // Characterization of the current implementation: `history_limit` is
    // validated and stored on the config, but `SessionStore` still creates
    // `EditHistory::default()` (limit 64). Do not fix this here; the registry
    // refactor is allowed to change it deliberately.
    assert_eq!(service.sessions.history_mut("alice").limit, 64);
}

#[test]
fn permission_denied_reports_the_exact_node() {
    struct DenyAll;
    impl PermissionCheck for DenyAll {
        fn allowed(&self, _player: &str, _node: &str) -> bool {
            false
        }
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let mut service = WorldEditService::new(dir.path());
    let mut world = MemoryWorld::new(common::WORLD);
    let mut sink: Vec<String> = Vec::new();

    match service.execute("alice", "//set stone", &DenyAll, &mut world, &mut sink) {
        Err(error @ WorldEditError::PermissionDenied(_)) => {
            assert_eq!(
                error,
                WorldEditError::PermissionDenied("sunrise.worldedit.set".to_owned())
            );
            assert_eq!(
                error.to_string(),
                "missing permission sunrise.worldedit.set"
            );
        }
        other => panic!("expected PermissionDenied, got {other:?}"),
    }

    // The permission is checked before any selection or clipboard lookup.
    match service.execute("alice", "//copy", &DenyAll, &mut world, &mut sink) {
        Err(WorldEditError::PermissionDenied(node)) => {
            assert_eq!(node, "sunrise.worldedit.copy");
        }
        other => panic!("expected PermissionDenied, got {other:?}"),
    }
}

#[test]
fn service_new_uses_the_given_modules_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = WorldEditService::new(dir.path());
    assert_eq!(service.config.modules_dir, dir.path());
    assert_eq!(service.modules.root(), dir.path());
    assert_eq!(service.wand_item, "minecraft:wooden_axe");
    assert_eq!(service.limit, None);
}
