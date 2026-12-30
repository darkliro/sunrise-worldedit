use std::path::Path;

use sunrise_plugin_sdk::actor::{CommandActor, VecMessageSink};
use sunrise_plugin_sdk::admin::{BanList, OperatorList, Whitelist};
use sunrise_plugin_sdk::batch::ReferenceBatchHost;
use sunrise_plugin_sdk::capabilities::{
    BatchHandle, BatchHost, BatchOptions, BatchOwner, BatchRegion, HostTeardownToken,
};
use sunrise_plugin_sdk::command::{
    CommandDispatcher, CommandHandler, CommandOwner, CommandSpec, TabCompleter,
};
use sunrise_plugin_sdk::component::Component;
use sunrise_plugin_sdk::config::ConfigStore;
use sunrise_plugin_sdk::entity::EntityId;
use sunrise_plugin_sdk::error::{SdkError, SdkResult};
use sunrise_plugin_sdk::event::EventBus;
use sunrise_plugin_sdk::feedback::FeedbackSink;
use sunrise_plugin_sdk::folia::{
    AsyncScheduler, EntityScheduler, FoliaHost, FoliaSchedulerHandle, GlobalRegionScheduler,
    RegionScheduler,
};
use sunrise_plugin_sdk::hologram::HologramHost;
use sunrise_plugin_sdk::identity::{PlayerId, PlayerRef, WorldId};
use sunrise_plugin_sdk::lifecycle::PluginLogger;
use sunrise_plugin_sdk::live_host::LiveServerHost;
use sunrise_plugin_sdk::manager::{PluginManager, PluginState};
use sunrise_plugin_sdk::permission::PermissionProvider;
use sunrise_plugin_sdk::player::{MockPlayer, OfflinePlayer, Player};
use sunrise_plugin_sdk::plugin::{CommandResult, ServiceRegistry};
use sunrise_plugin_sdk::recipe::RecipeRegistry;
use sunrise_plugin_sdk::scoreboard::Scoreboard;
use sunrise_plugin_sdk::server::{CommandHost, DynScheduler, PluginHost, ServerContext, TickPhase};
use sunrise_plugin_sdk::spatial::{BlockPos, Location};
use sunrise_plugin_sdk::world::{ContainerWorld, MockWorld, World};
use sunrise_worldedit::sdk_plugin::{PLUGIN_NAME, WorldEditPlugin, WorldEditSdkService};

struct BatchTestHost {
    inner: ReferenceBatchHost,
    opens: usize,
    flushes: usize,
    revokes: usize,
}

impl BatchTestHost {
    fn new() -> Self {
        Self {
            inner: ReferenceBatchHost::new(),
            opens: 0,
            flushes: 0,
            revokes: 0,
        }
    }

    fn inner_mut(&mut self) -> &mut ReferenceBatchHost {
        &mut self.inner
    }
}

impl ServerContext for BatchTestHost {
    fn with_world(&mut self, id: &WorldId, f: &mut dyn FnMut(&mut dyn World)) -> bool {
        ServerContext::with_world(&mut self.inner, id, f)
    }

    fn with_container_world(
        &mut self,
        id: &WorldId,
        f: &mut dyn FnMut(&mut dyn ContainerWorld),
    ) -> bool {
        ServerContext::with_container_world(&mut self.inner, id, f)
    }

    fn batch_host(&mut self) -> Option<&mut dyn BatchHost> {
        Some(self as &mut dyn BatchHost)
    }

    fn chunk_world_host(
        &mut self,
    ) -> Option<&mut dyn sunrise_plugin_sdk::chunk_world::ChunkWorldHost> {
        ServerContext::chunk_world_host(&mut self.inner)
    }

    fn display_host(&mut self) -> Option<&mut dyn sunrise_plugin_sdk::display::DisplayHost> {
        None
    }

    fn inventory_tx_host(
        &mut self,
    ) -> Option<&mut dyn sunrise_plugin_sdk::inventory_tx::InventoryTxHost> {
        None
    }

    fn network_host(&mut self) -> Option<&mut dyn sunrise_plugin_sdk::network::NetworkHost> {
        None
    }

    fn custom_entity_host(
        &mut self,
    ) -> Option<&mut dyn sunrise_plugin_sdk::custom_entity::CustomEntityHost> {
        None
    }

    fn effect_host(&mut self) -> Option<&mut dyn sunrise_plugin_sdk::effect::EffectHost> {
        None
    }

    fn hologram_host(&mut self) -> Option<&mut dyn HologramHost> {
        ServerContext::hologram_host(&mut self.inner)
    }

    fn player_by_entity(&self, id: EntityId) -> Option<PlayerId> {
        ServerContext::player_by_entity(&self.inner, id)
    }

    fn is_primary_thread(&self) -> bool {
        true
    }

    fn tick_phase(&self) -> TickPhase {
        TickPhase::Idle
    }

    fn world_ids(&self) -> Vec<WorldId> {
        ServerContext::world_ids(&self.inner)
    }

    fn online_players(&self) -> Vec<PlayerRef> {
        ServerContext::online_players(&self.inner)
    }

    fn with_player(&mut self, id: PlayerId, f: &mut dyn FnMut(&mut dyn Player)) -> bool {
        ServerContext::with_player(&mut self.inner, id, f)
    }

    fn player_by_name(&self, name: &str) -> Option<PlayerId> {
        ServerContext::player_by_name(&self.inner, name)
    }

    fn online_player_ids(&self) -> Vec<PlayerId> {
        ServerContext::online_player_ids(&self.inner)
    }

    fn offline_player(&self, id: PlayerId) -> Option<&dyn OfflinePlayer> {
        ServerContext::offline_player(&self.inner, id)
    }

    fn offline_player_by_name(&self, name: &str) -> Option<&dyn OfflinePlayer> {
        ServerContext::offline_player_by_name(&self.inner, name)
    }

    fn broadcast(&mut self, msg: &Component) {
        ServerContext::broadcast(&mut self.inner, msg);
    }

    fn send_plugin_message(
        &mut self,
        player: PlayerId,
        channel: &str,
        data: &[u8],
    ) -> SdkResult<()> {
        ServerContext::send_plugin_message(&mut self.inner, player, channel, data)
    }

    fn feedback_mut(&mut self) -> &mut dyn FeedbackSink {
        ServerContext::feedback_mut(&mut self.inner)
    }

    fn permissions(&self) -> &dyn PermissionProvider {
        ServerContext::permissions(&self.inner)
    }

    fn permissions_mut(&mut self) -> &mut dyn PermissionProvider {
        ServerContext::permissions_mut(&mut self.inner)
    }

    fn config(&self) -> &dyn ConfigStore {
        ServerContext::config(&self.inner)
    }

    fn logger(&self) -> &dyn PluginLogger {
        ServerContext::logger(&self.inner)
    }

    fn data_dir(&self) -> &Path {
        ServerContext::data_dir(&self.inner)
    }

    fn folia_handle(&self) -> FoliaSchedulerHandle {
        ServerContext::folia_handle(&self.inner)
    }

    fn scheduler_mut(&mut self) -> &mut dyn DynScheduler {
        ServerContext::scheduler_mut(&mut self.inner)
    }

    fn services(&self) -> &ServiceRegistry {
        ServerContext::services(&self.inner)
    }

    fn services_mut(&mut self) -> &mut ServiceRegistry {
        ServerContext::services_mut(&mut self.inner)
    }

    fn scoreboard(&self) -> &Scoreboard {
        ServerContext::scoreboard(&self.inner)
    }

    fn scoreboard_mut(&mut self) -> &mut Scoreboard {
        ServerContext::scoreboard_mut(&mut self.inner)
    }

    fn ban_list_mut(&mut self) -> &mut BanList {
        ServerContext::ban_list_mut(&mut self.inner)
    }

    fn whitelist_mut(&mut self) -> &mut Whitelist {
        ServerContext::whitelist_mut(&mut self.inner)
    }

    fn operators_mut(&mut self) -> &mut OperatorList {
        ServerContext::operators_mut(&mut self.inner)
    }

    fn register_command(
        &mut self,
        owner: CommandOwner<'_>,
        spec: CommandSpec,
        handler: CommandHandler,
    ) -> SdkResult<()> {
        ServerContext::register_command(&mut self.inner, owner, spec, handler)
    }

    fn register_command_with_completer(
        &mut self,
        owner: CommandOwner<'_>,
        spec: CommandSpec,
        handler: CommandHandler,
        completer: TabCompleter,
    ) -> SdkResult<()> {
        ServerContext::register_command_with_completer(
            &mut self.inner,
            owner,
            spec,
            handler,
            completer,
        )
    }

    fn recipes_mut(&mut self) -> &mut RecipeRegistry {
        ServerContext::recipes_mut(&mut self.inner)
    }

    fn event_bus(&self) -> &EventBus {
        ServerContext::event_bus(&self.inner)
    }

    fn event_bus_mut(&mut self) -> &mut EventBus {
        ServerContext::event_bus_mut(&mut self.inner)
    }

    fn global_scheduler_mut(&mut self) -> &mut dyn GlobalRegionScheduler {
        ServerContext::global_scheduler_mut(&mut self.inner)
    }

    fn region_scheduler_mut(&mut self) -> &mut dyn RegionScheduler {
        ServerContext::region_scheduler_mut(&mut self.inner)
    }

    fn entity_scheduler_mut(&mut self) -> &mut dyn EntityScheduler {
        ServerContext::entity_scheduler_mut(&mut self.inner)
    }

    fn async_scheduler_mut(&mut self) -> &mut dyn AsyncScheduler {
        ServerContext::async_scheduler_mut(&mut self.inner)
    }

    fn dispatch_depth(&self) -> usize {
        ServerContext::dispatch_depth(&self.inner)
    }

    fn enter_dispatch(&mut self) -> SdkResult<()> {
        ServerContext::enter_dispatch(&mut self.inner)
    }

    fn exit_dispatch(&mut self) {
        ServerContext::exit_dispatch(&mut self.inner);
    }
}

impl CommandHost for BatchTestHost {
    fn commands_mut(&mut self) -> &mut CommandDispatcher {
        self.inner.host_mut().commands_mut()
    }
}

impl FoliaHost for BatchTestHost {
    fn cancel_plugin(&mut self, plugin: &str) -> usize {
        FoliaHost::cancel_plugin(self.inner.host_mut(), plugin)
    }
}

impl PluginHost for BatchTestHost {
    fn cancel_plugin_tasks(&mut self, name: &str) -> usize {
        PluginHost::cancel_plugin_tasks(self.inner.host_mut(), name)
    }

    fn revoke_plugin_generations(&mut self, name: &str) {
        PluginHost::revoke_plugin_generations(self.inner.host_mut(), name);
    }
}

impl BatchHost for BatchTestHost {
    fn open_batch(
        &mut self,
        owner: &BatchOwner,
        region: BatchRegion,
        options: BatchOptions,
    ) -> SdkResult<Box<dyn BatchHandle>> {
        self.opens += 1;
        BatchHost::open_batch(&mut self.inner, owner, region, options)
    }

    fn flush_batch(
        &mut self,
        owner: &BatchOwner,
        batch: Box<dyn BatchHandle>,
    ) -> SdkResult<sunrise_plugin_sdk::capabilities::BatchReport> {
        self.flushes += 1;
        BatchHost::flush_batch(&mut self.inner, owner, batch)
    }

    fn revoke_batches(&mut self, owner: &BatchOwner) -> usize {
        self.revokes += 1;
        BatchHost::revoke_batches(&mut self.inner, owner)
    }

    fn revoke_plugin_batches(&mut self, token: &HostTeardownToken, plugin: &str) -> usize {
        BatchHost::revoke_plugin_batches(&mut self.inner, token, plugin)
    }
}

fn dispatch<H: ServerContext + CommandHost>(
    host: &mut H,
    actor: &CommandActor,
    line: &str,
) -> (SdkResult<CommandResult>, Vec<String>) {
    let dispatcher = std::mem::take(host.commands_mut());
    let mut sink = VecMessageSink::new();
    let result = dispatcher.dispatch(actor, host, line, &mut sink);
    *host.commands_mut() = dispatcher;
    (result, sink.messages().to_vec())
}

fn block_key(host: &mut BatchTestHost, world: &WorldId, pos: BlockPos) -> Option<String> {
    let mut key = None;
    ServerContext::with_world(host, world, &mut |w| {
        key = Some(w.get_block(pos).material.key().to_string());
    });
    key
}

fn plugin_error(error: impl std::fmt::Display) -> SdkError {
    SdkError::PluginError(error.to_string())
}

#[test]
fn adopts_batch_host_for_block_edits_and_revokes_on_disable() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0x1111_2222_3333_4444_5555_6666_7777_8888);
    let spawn = Location::at(world.clone(), 0.0, 64.0, 0.0);
    let data_root = tempfile::tempdir().map_err(plugin_error)?;

    let mut host = BatchTestHost::new();
    host.inner_mut()
        .host_mut()
        .server_mut()
        .set_data_dir(data_root.path());
    let mut mock = MockWorld::new(world.clone());
    mock.load_chunk(sunrise_plugin_sdk::spatial::ChunkPos::new(0, 0));
    host.inner_mut().host_mut().server_mut().add_world(mock);
    host.inner_mut()
        .host_mut()
        .server_mut()
        .add_player(MockPlayer::new(player, "Steve", spawn.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(WorldEditPlugin::new()))?;
    let enabled = manager.enable_all(&mut host)?;
    assert_eq!(enabled, vec![PLUGIN_NAME]);
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Enabled));

    let service = host.services().require::<WorldEditSdkService>()?;
    assert_eq!(
        service.storage_root(),
        data_root.path().join(PLUGIN_NAME).join("modules")
    );

    let actor = CommandActor::player(PlayerRef::new(player, "Steve"), Some(spawn));
    let (result, _) = dispatch(&mut host, &actor, "/pos1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))));
    let (result, messages) = dispatch(&mut host, &actor, "/we pos2 1 64 1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &actor, "/we set stone");
    assert!(
        matches!(result, Ok(CommandResult::Ok(_))),
        "{result:?} {messages:?}"
    );

    assert!(host.opens > 0, "block edit must open a BatchHost batch");
    assert!(host.flushes > 0, "block edit must flush its batch");
    let key = block_key(&mut host, &world, BlockPos::new(0, 64, 0));
    assert!(
        key.as_deref().is_some_and(|key| key.contains("stone")),
        "edited block key: {key:?}"
    );

    manager.disable_plugin(PLUGIN_NAME, &mut host)?;
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Disabled));
    assert!(
        host.revokes > 0,
        "on_disable must revoke the stored batch owner"
    );
    assert!(host.folia_handle().is_empty());
    assert!(host.services().is_empty());
    Ok(())
}

#[test]
fn falls_back_without_batch_host_and_cleans_up_on_disable() -> SdkResult<()> {
    let world = WorldId::new("overworld")?;
    let player = PlayerId::new(0x9999_8888_7777_6666_5555_4444_3333_2222);
    let spawn = Location::at(world.clone(), 0.0, 64.0, 0.0);
    let data_root = tempfile::tempdir().map_err(plugin_error)?;

    let mut host = LiveServerHost::new();
    host.server_mut().set_data_dir(data_root.path());
    let mut mock = MockWorld::new(world.clone());
    mock.load_chunk(sunrise_plugin_sdk::spatial::ChunkPos::new(0, 0));
    host.server_mut().add_world(mock);
    host.server_mut()
        .add_player(MockPlayer::new(player, "Alex", spawn.clone()));

    let mut manager = PluginManager::new();
    manager.register(Box::new(WorldEditPlugin::new()))?;
    let enabled = manager.enable_all(&mut host)?;
    assert_eq!(enabled, vec![PLUGIN_NAME]);
    assert!(host.batch_host().is_none());

    let actor = CommandActor::player(PlayerRef::new(player, "Alex"), Some(spawn));
    let (result, _) = dispatch(&mut host, &actor, "/pos1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))));
    let (result, messages) = dispatch(&mut host, &actor, "/we pos2 1 64 1");
    assert!(matches!(result, Ok(CommandResult::Ok(_))), "{messages:?}");
    let (result, messages) = dispatch(&mut host, &actor, "/we set stone");
    assert!(
        matches!(result, Ok(CommandResult::Ok(_))),
        "{result:?} {messages:?}"
    );

    let mut key = None;
    host.with_world(&world, &mut |w| {
        key = Some(
            w.get_block(BlockPos::new(0, 64, 0))
                .material
                .key()
                .to_string(),
        );
    });
    assert!(
        key.as_deref().is_some_and(|key| key.contains("stone")),
        "edited block key: {key:?}"
    );

    manager.disable_plugin(PLUGIN_NAME, &mut host)?;
    assert_eq!(manager.state(PLUGIN_NAME), Some(&PluginState::Disabled));
    assert!(host.folia_handle().is_empty());
    assert!(host.services().is_empty());
    Ok(())
}
