//! End-to-end lifecycle test for `sunrise-worldedit` as an SDK v3.3.0 plugin.

use sunrise_plugin_sdk::actor::{CommandActor, VecMessageSink};
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::event::dispatch_event;
use sunrise_plugin_sdk::events::player::PlayerQuitEvent;
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef, WorldId};
use sunrise_plugin_sdk::live_host::LiveServerHost;
use sunrise_plugin_sdk::manager::{PluginManager, PluginState};
use sunrise_plugin_sdk::player::MockPlayer;
use sunrise_plugin_sdk::plugin::CommandResult;
use sunrise_plugin_sdk::spatial::Location;
use sunrise_plugin_sdk::world::MockWorld;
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

#[test]
fn worldedit_plugin_boots_serves_commands_and_tears_down() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
    let spawn = Location::at(world.clone(), 0.0, 64.0, 0.0);

    let mut host = LiveServerHost::new();
    host.server_mut().add_world(MockWorld::new(world.clone()));
    host.server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(WorldEditPlugin::new()))?;
    let enabled = manager.enable_all(&mut host)?;
    assert_eq!(enabled, vec![PLUGIN_NAME]);
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Enabled));
    assert_eq!(host.commands().command_count(), 5);

    let service = host.services().require::<WorldEditSdkService>()?;
    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn));

    let (result, messages) = dispatch(&mut host, &actor, "/worldedit wand");
    assert!(matches!(result, Ok(CommandResult::Ok(Some(_)))));
    let text = messages.join("\n").to_lowercase();
    assert!(
        text.contains("wand") || text.contains("wooden_axe"),
        "messages: {messages:?}"
    );

    let (result, _) = dispatch(&mut host, &actor, "/pos1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))));
    assert!(service.has_selection(player));

    let (result, _) = dispatch(&mut host, &actor, "/we pos2 2 65 2");
    assert!(matches!(result, Ok(CommandResult::Ok(_))));
    assert_eq!(service.session_count(), 1);

    dispatch_event(
        &mut host,
        &mut PlayerQuitEvent {
            player,
            quit_message: None,
        },
    )?;
    assert!(!service.has_selection(player));
    assert_eq!(service.session_count(), 0);

    manager.disable_all(&mut host)?;
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Disabled));
    assert_eq!(host.commands().command_count(), 0);
    assert_eq!(host.event_bus().listener_count_for::<PlayerQuitEvent>(), 0);
    assert!(host.services().get::<WorldEditSdkService>().is_none());
    assert!(host.services().is_empty());
    assert!(host.folia().folia_handle().is_empty());
    Ok(())
}
