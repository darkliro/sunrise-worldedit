//! WorldUuid tracking, teardown cleanup and mismatch rejection for the SDK binding.

use sunrise_plugin_sdk::actor::{CommandActor, VecMessageSink};
use sunrise_plugin_sdk::error::{SdkError, SdkResult};
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef, WorldId};
use sunrise_plugin_sdk::live_host::LiveServerHost;
use sunrise_plugin_sdk::manager::{PluginManager, PluginState};
use sunrise_plugin_sdk::player::MockPlayer;
use sunrise_plugin_sdk::plugin::CommandResult;
use sunrise_plugin_sdk::server::ServerContext;
use sunrise_plugin_sdk::spatial::{BlockPos, ChunkPos, Location};
use sunrise_plugin_sdk::world::{MockWorld, WorldUuid};
use sunrise_worldedit::sdk_plugin::{PLUGIN_NAME, WorldEditPlugin, WorldEditSdkService};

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

fn loaded_world(id: &WorldId, uuid: WorldUuid) -> MockWorld {
    let mut world = MockWorld::new(id.clone()).with_uuid(uuid);
    world.load_chunk(ChunkPos::new(0, 0));
    world
}

fn block_key(host: &mut LiveServerHost, world: &WorldId, pos: BlockPos) -> String {
    let mut key = String::new();
    host.with_world(world, &mut |w| {
        key = w.get_block(pos).material.key().to_string();
    });
    key
}

#[test]
fn tracks_world_uuids_rejects_mismatches_and_clears_on_disable() -> SdkResult<()> {
    let overworld = WorldId::new("overworld")?;
    let creative = WorldId::new("creative")?;
    let original_uuid = WorldUuid::new(0x1111_2222_3333_4444);
    let replacement_uuid = WorldUuid::new(0x9999_aaaa_bbbb_cccc);
    let creative_uuid = WorldUuid::new(0x5555_6666_7777_8888);
    let player = PlayerId::new(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
    let other = PlayerId::new(0x2222_3333_4444_5555_6666_7777_8888_9999);
    let spawn = Location::at(overworld.clone(), 0.0, 64.0, 0.0);
    let other_spawn = Location::at(creative.clone(), 0.0, 64.0, 0.0);
    let data_root =
        tempfile::tempdir().map_err(|error| SdkError::PluginError(error.to_string()))?;

    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_root.path());
    host.server_mut()
        .add_world(loaded_world(&overworld, original_uuid));
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));

    let plugin = WorldEditPlugin::new();
    let service: std::sync::Arc<WorldEditSdkService> = plugin.service();
    let mut manager = PluginManager::new();
    manager.register(Box::new(plugin))?;
    let enabled = manager.enable_all(&mut host)?;
    assert_eq!(enabled, vec![PLUGIN_NAME]);

    assert_eq!(service.world_uuid("overworld"), Some(original_uuid));
    assert_eq!(service.tracked_world_uuids().len(), 1);

    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn));
    let (result, messages) = dispatch(&mut host, &actor, "/pos1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &actor, "/we pos2 1 64 1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &actor, "/we set stone");
    assert!(
        matches!(result, Ok(CommandResult::Ok(_))),
        "{result:?} {messages:?}"
    );
    let (result, messages) = dispatch(&mut host, &actor, "/we set dirt");
    assert!(
        matches!(result, Ok(CommandResult::Ok(_))),
        "{result:?} {messages:?}"
    );
    let (result, messages) = dispatch(&mut host, &actor, "/undo");
    assert!(
        matches!(result, Ok(CommandResult::Ok(_))),
        "{result:?} {messages:?}"
    );

    // A world created after enable is adopted on its first edit.
    host.server_mut()
        .add_world(loaded_world(&creative, creative_uuid));
    host.server_mut()
        .add_player(MockPlayer::new(other, "Alex", other_spawn.clone()));
    let other_actor = CommandActor::player(PlayerRef::new(other, "Alex"), Some(other_spawn));
    let (result, messages) = dispatch(&mut host, &other_actor, "/pos1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &other_actor, "/we pos2 0 64 0");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &other_actor, "/we set dirt");
    assert!(
        matches!(result, Ok(CommandResult::Ok(_))),
        "{result:?} {messages:?}"
    );
    assert_eq!(service.world_uuid("creative"), Some(creative_uuid));
    assert_eq!(service.tracked_world_uuids().len(), 2);

    // Reload/rename the overworld under the same id with a different UUID.
    host.server_mut()
        .add_world(loaded_world(&overworld, replacement_uuid));

    for line in ["/we set stone", "/undo", "/we redo"] {
        let (result, messages) = dispatch(&mut host, &actor, line);
        match result {
            Ok(CommandResult::Error(message)) => {
                assert!(message.contains("UUID"), "{line}: {message}");
            }
            other => {
                panic!("{line} should be rejected on UUID mismatch, got {other:?} {messages:?}")
            }
        }
    }
    assert_eq!(
        block_key(&mut host, &overworld, BlockPos::new(0, 64, 0)),
        "minecraft:air"
    );

    manager.disable_all(&mut host)?;
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Disabled));
    assert!(service.tracked_world_uuids().is_empty());
    assert_eq!(service.world_uuid("overworld"), None);
    Ok(())
}
