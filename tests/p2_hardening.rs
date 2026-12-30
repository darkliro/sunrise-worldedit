//! P2 hardening: config loading, volume limits, protection seam, confined
//! atomic storage and crash-restart behaviour.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use glam::IVec3;
use sunrise_plugin_sdk::actor::{CommandActor, VecMessageSink};
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef, WorldId};
use sunrise_plugin_sdk::live_host::LiveServerHost;
use sunrise_plugin_sdk::manager::PluginManager;
use sunrise_plugin_sdk::player::MockPlayer;
use sunrise_plugin_sdk::plugin::CommandResult;
use sunrise_plugin_sdk::spatial::{ChunkPos, Location};
use sunrise_plugin_sdk::world::{MockWorld, WorldUuid};
use sunrise_worldedit::config::WorldEditConfig;
use sunrise_worldedit::model::snapshot::{SnapshotSlot, SnapshotStore};
use sunrise_worldedit::modules::ModuleLibrary;
use sunrise_worldedit::sdk_plugin::{WorldEditPlugin, WorldEditSdkService};
use sunrise_worldedit::*;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "sunrise-worldedit-p2-{tag}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("temp dir");
    path
}

fn dispatch(
    host: &mut LiveServerHost,
    actor: &CommandActor,
    line: &str,
) -> (SdkResult<CommandResult>, Vec<String>) {
    let dispatcher = std::mem::take(host.commands_mut());
    let mut sink = VecMessageSink::new();
    let result = dispatcher.dispatch(actor, host, line, &mut sink);
    *host.commands_mut() = dispatcher;
    (result, sink.messages().to_vec())
}

struct DenyAll;

impl ProtectionCheck for DenyAll {
    fn can_edit(&self, _player: &str, _world: &str, _pos: IVec3) -> bool {
        false
    }
}

fn selection() -> CuboidSelection {
    CuboidSelection::new("test:world", IVec3::ZERO, IVec3::new(4, 0, 4))
}

fn service_in(dir: &PathBuf) -> WorldEditService {
    WorldEditService::new(dir)
}

#[test]
fn volume_limit_is_enforced_by_the_command_context() {
    let dir = temp_dir("limit");
    let config = WorldEditConfig {
        modules_dir: dir.clone(),
        max_volume: Some(5),
        ..WorldEditConfig::default()
    };
    let mut service = WorldEditService::with_config(config);
    let mut world = MemoryWorld::new("test:world");
    let mut sink = Vec::new();
    service.set_selection("alice", selection());
    service.set_player_pose("alice", IVec3::ZERO);
    let error = service
        .execute("alice", "//set stone", &AllowAll, &mut world, &mut sink)
        .expect_err("volume above limit must be rejected");
    assert!(error.to_string().contains("limit"), "{error}");
    assert_eq!(world.block_count(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn protection_seam_blocks_edits_and_snapshots() {
    let dir = temp_dir("protection");
    let mut service = service_in(&dir);
    let mut world = MemoryWorld::new("test:world");
    world.set_protection(Box::new(DenyAll));
    service.set_selection("alice", selection());
    let mut sink = Vec::new();
    let error = service
        .execute("alice", "//set stone", &AllowAll, &mut world, &mut sink)
        .expect_err("denied edit must fail");
    assert!(
        matches!(error, WorldEditError::PermissionDenied(_)),
        "{error}"
    );
    assert_eq!(world.block_count(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sdk_loads_config_and_limits_volume() -> SdkResult<()> {
    let root = temp_dir("sdk-config");
    let plugin_dir = root.join("sunrise-worldedit");
    fs::create_dir_all(&plugin_dir).expect("plugin dir");
    let config = WorldEditConfig {
        modules_dir: PathBuf::from("modules"),
        snapshot_dir: PathBuf::from("snapshots"),
        max_volume: Some(5),
        ..WorldEditConfig::default()
    };
    config
        .save(plugin_dir.join("config.toml"))
        .expect("save config");

    let world = WorldId::new("overworld")?;
    let uuid = WorldUuid::new(0x1234_5678);
    let player = PlayerId::new(0x42);
    let mut mock_world = MockWorld::new(world.clone()).with_uuid(uuid);
    mock_world.load_chunk(ChunkPos::new(0, 0));

    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(&root);
    host.server_mut().add_world(mock_world);
    let spawn = Location::at(world, 0.0, 64.0, 0.0);
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));
    let plugin = WorldEditPlugin::new();
    let service: Arc<WorldEditSdkService> = plugin.service();
    let mut manager = PluginManager::new();
    manager.register(Box::new(plugin))?;
    manager.enable_all(&mut host)?;
    assert_eq!(service.storage_root(), plugin_dir.join("modules"));

    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn));
    let (result, messages) = dispatch(&mut host, &actor, "/pos1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &actor, "/we pos2 4 64 4");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &actor, "/we set stone");
    match result {
        Ok(CommandResult::Error(message)) => assert!(message.contains("limit"), "{message}"),
        other => panic!("expected volume limit error, got {other:?} {messages:?}"),
    }

    manager.disable_all(&mut host)?;
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn snapshots_and_modules_survive_crash_with_ignored_temps() {
    let root = temp_dir("crash");
    let snapshot_root = root.join("snapshots");
    let mut world = MemoryWorld::new("test:world");
    world.put(IVec3::new(1, 0, 1), "minecraft:stone");
    let capture_selection = CuboidSelection::new("test:world", IVec3::ZERO, IVec3::new(2, 2, 2));
    {
        let store = SnapshotStore::new(&snapshot_root);
        let meta = store
            .capture_slot(
                &mut world,
                &capture_selection,
                "before",
                SnapshotSlot::Before,
            )
            .expect("capture");
        assert_eq!(meta.block_count, 27);
    }
    fs::write(snapshot_root.join("1.snapshot.tmp-dead"), b"partial").expect("stale snapshot temp");
    let reloaded = SnapshotStore::new(&snapshot_root);
    let list = reloaded.list().expect("list after restart");
    assert_eq!(list.len(), 1);
    let loaded = reloaded.load(list[0].id).expect("load snapshot");
    assert_eq!(loaded.meta.name, "before");

    let modules_root = root.join("modules");
    let library = ModuleLibrary::new(&modules_root);
    let mut module = ModularBlock::new("house", IVec3::new(2, 1, 2));
    module.palette = vec!["minecraft:stone".to_owned()];
    module.blocks = vec![0; 4];
    let saved = library.save(&module).expect("save module");
    fs::write(modules_root.join("house.bin.tmp-dead"), b"partial").expect("stale module temp");
    let restarted = ModuleLibrary::new(&modules_root);
    let loaded = restarted.load("house").expect("load module after restart");
    assert_eq!(loaded.name, "house");
    assert_eq!(loaded.blocks.len(), 4);

    // A symlinked module file must be rejected instead of followed.
    let outside = temp_dir("outside");
    let evil = outside.join("target.bin");
    fs::write(&evil, fs::read(&saved).expect("bytes")).expect("write outside");
    symlink(&evil, modules_root.join("linked.bin")).expect("symlink module");
    assert!(restarted.load("linked").is_err());

    // Traversal in schematic names is rejected.
    let mut service = service_in(&modules_root);
    let mut mem = MemoryWorld::new("test:world");
    service.set_selection("alice", selection());
    let mut sink = Vec::new();
    let error = service
        .execute(
            "alice",
            "//schem save ../escape",
            &AllowAll,
            &mut mem,
            &mut sink,
        )
        .expect_err("traversal must be rejected");
    assert!(
        error.to_string().contains("invalid schematic name"),
        "{error}"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
}
