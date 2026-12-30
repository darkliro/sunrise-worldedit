//! `sunrise-plugin-sdk` 8.2.0 host binding for the WorldEdit engine.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use glam::{IVec3, Vec3};
use sunrise_plugin_sdk::actor::CommandActor;
use sunrise_plugin_sdk::brigadier::ArgumentType;
use sunrise_plugin_sdk::capabilities::{BatchHost, BatchOptions, BatchOwner, BatchRegion};
use sunrise_plugin_sdk::command::{ArgSpec, CommandSpec};
use sunrise_plugin_sdk::component::Component;
use sunrise_plugin_sdk::entity::EquipmentSlot;
use sunrise_plugin_sdk::error::{SdkError, SdkResult};
use sunrise_plugin_sdk::event::{Cancellable, EventPriority};
use sunrise_plugin_sdk::events::player::{InteractAction, PlayerInteractEvent, PlayerQuitEvent};
use sunrise_plugin_sdk::folia::FoliaTaskId;
use sunrise_plugin_sdk::identity::{PlayerId, WorldId};
use sunrise_plugin_sdk::item::{ItemStack, MaterialId};
use sunrise_plugin_sdk::manager::{Plugin, PluginContext};
use sunrise_plugin_sdk::plugin::{ApiVersion, CommandResult, PluginMeta};
use sunrise_plugin_sdk::server::ServerContext;
use sunrise_plugin_sdk::spatial::{BlockPos, ChunkPos};
use sunrise_plugin_sdk::world::{BlockState as SdkBlockState, World as SdkWorld, WorldUuid};

use crate::commands::{Permit, WorldEditService};
use crate::config::WorldEditConfig;
use crate::error::WorldEditError;
use crate::types::{
    BlockChange, BuiltinMaskContext, CuboidSelection, MaskContext, Nbt, ParsedState,
};
use crate::wand::{ClickButton, WandAction};
use crate::world::{ParticleSink, ProtectionCheck, WorldEditWorld};

struct NoopParticles;

impl ParticleSink for NoopParticles {
    fn particle(&mut self, _kind: &str, _pos: Vec3) {}
}

/// The plugin manifest name used by the SDK manager.
pub const PLUGIN_NAME: &str = "sunrise-worldedit";

/// Thread-safe facade over [`WorldEditService`] shared with the command handlers.
pub struct WorldEditSdkService {
    engine: Mutex<WorldEditService>,
    batch_owner: Mutex<Option<BatchOwner>>,
    world_uuids: Mutex<HashMap<String, WorldUuid>>,
    protection: Mutex<Option<Arc<dyn ProtectionCheck>>>,
}

impl WorldEditSdkService {
    pub fn new(modules_root: impl AsRef<Path>) -> Self {
        Self {
            engine: Mutex::new(WorldEditService::new(modules_root)),
            batch_owner: Mutex::new(None),
            world_uuids: Mutex::new(HashMap::new()),
            protection: Mutex::new(None),
        }
    }

    /// Install the host protection adapter (WorldGuard, claims, or a test).
    pub fn set_protection(&self, protection: Option<Arc<dyn ProtectionCheck>>) {
        *self
            .protection
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = protection;
    }

    fn protection(&self) -> Option<Arc<dyn ProtectionCheck>> {
        self.protection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Apply a loaded runtime configuration to the engine.
    pub fn configure(&self, config: WorldEditConfig) {
        let mut engine = self.lock();
        engine.update_config(config);
    }

    fn lock(&self) -> MutexGuard<'_, WorldEditService> {
        self.engine.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn world_uuids(&self) -> MutexGuard<'_, HashMap<String, WorldUuid>> {
        self.world_uuids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn current_world_uuid(server: &mut dyn ServerContext, world_id: &WorldId) -> WorldUuid {
        let host_uuid = server
            .chunk_world_host()
            .and_then(|host| host.world_uuid(world_id));
        resolve_world_uuid(host_uuid, world_id)
    }

    fn track_server_worlds(&self, server: &mut dyn ServerContext) {
        let ids = server.world_ids();
        let mut tracked = self.world_uuids();
        for id in ids {
            let uuid = Self::current_world_uuid(server, &id);
            tracked.insert(id.key().to_owned(), uuid);
        }
    }

    fn check_world_uuid(
        &self,
        server: &mut dyn ServerContext,
        world_id: &WorldId,
    ) -> Result<WorldUuid, String> {
        let current = Self::current_world_uuid(server, world_id);
        let mut tracked = self.world_uuids();
        if let Some(recorded) = tracked.get(world_id.key()) {
            if *recorded != current {
                return Err(format!(
                    "world '{}' UUID changed from {recorded} to {current}; refusing edit into a mismatched world",
                    world_id.key()
                ));
            }
            return Ok(*recorded);
        }
        tracked.insert(world_id.key().to_owned(), current);
        Ok(current)
    }

    fn clear_world_uuids(&self) {
        self.world_uuids().clear();
    }

    /// The tracked UUID for `world`, once resolved from the host or its deterministic fallback.
    pub fn world_uuid(&self, world: &str) -> Option<WorldUuid> {
        WorldId::new(world)
            .ok()
            .and_then(|id| self.world_uuids().get(id.key()).copied())
    }

    pub fn tracked_world_uuids(&self) -> HashMap<String, WorldUuid> {
        self.world_uuids().clone()
    }

    fn adopt_batch_host(&self, owner: BatchOwner) {
        *self
            .batch_owner
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(owner);
    }

    fn clear_batch_host(&self) {
        *self
            .batch_owner
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn batch_owner(&self) -> Option<BatchOwner> {
        self.batch_owner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn release_batch_host(&self, server: &mut dyn ServerContext) {
        let owner = self
            .batch_owner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(owner) = owner
            && let Some(host) = server.batch_host()
        {
            let _ = host.revoke_batches(&owner);
        }
    }

    /// Point module and schematic storage at `root`, creating it if needed.
    pub fn relocate_storage(&self, root: impl AsRef<Path>) -> std::io::Result<()> {
        let root = root.as_ref();
        std::fs::create_dir_all(root)?;
        self.lock().set_modules_root(root);
        Ok(())
    }

    /// The directory modules and schematics are read from and written to.
    pub fn storage_root(&self) -> std::path::PathBuf {
        self.lock().modules.root().to_path_buf()
    }

    /// Whether `item` is the configured wand item.
    pub fn is_wand_item(&self, item: &str) -> bool {
        self.lock().wand_matches(item)
    }

    /// The player's current selection, if any.
    pub fn selection(&self, player: PlayerId) -> Option<CuboidSelection> {
        self.lock().selection(&player_key(player)).cloned()
    }

    /// Record a wand click and apply the resulting corner to the selection.
    pub fn wand_click(
        &self,
        player: PlayerId,
        button: ClickButton,
        pos: IVec3,
        world: &str,
        shift: bool,
        tick: u64,
    ) -> WandAction {
        self.lock()
            .on_wand_click(&player_key(player), button, pos, world, shift, tick)
    }

    /// Whether `player` currently holds a selection.
    pub fn has_selection(&self, player: PlayerId) -> bool {
        self.lock()
            .sessions
            .selection(&player_key(player))
            .is_some()
    }

    /// Number of live per-player session records and selections.
    pub fn session_count(&self) -> usize {
        let engine = self.lock();
        engine.sessions.selections.len() + engine.sessions.players.len()
    }

    /// Drop every piece of state a disconnecting player holds.
    pub fn on_quit(&self, player: PlayerId) {
        self.lock().on_disconnect(&player_key(player));
    }

    pub fn tick(&self, server: &mut dyn ServerContext) {
        let mut engine = self.lock();
        if engine.pending.is_empty() {
            return;
        }
        let worlds: BTreeSet<String> = engine
            .pending
            .iter()
            .map(|edit| edit.job.history.world_id.clone())
            .collect();
        let tick = server.scheduler_mut().current_tick();
        let batch_owner = self.batch_owner();
        for world_id in worlds {
            let Ok(id) = WorldId::new(world_id.clone()) else {
                continue;
            };
            if self.check_world_uuid(server, &id).is_err() {
                engine
                    .pending
                    .retain(|edit| edit.job.history.world_id != world_id);
                continue;
            }
            let mut staged = if batch_owner.is_some() && server.batch_host().is_some() {
                Some(HashMap::new())
            } else {
                None
            };
            let protection = self.protection();
            server.with_world(&id, &mut |world| {
                let mut sink = NoopParticles;
                if let Some(staged) = staged.as_mut() {
                    let mut adapter = SdkStagedAdapter {
                        world,
                        staged,
                        protection: protection.clone(),
                    };
                    let _ = engine.tick_world_reporting(tick, &mut adapter, &mut sink, |_, _| {});
                } else {
                    let mut adapter = SdkWorldAdapter {
                        world,
                        protection: protection.clone(),
                    };
                    let _ = engine.tick_world_reporting(tick, &mut adapter, &mut sink, |_, _| {});
                }
            });
            if let (Some(owner), Some(staged)) = (batch_owner.as_ref(), staged.as_ref())
                && !staged.is_empty()
                && let Some(host) = server.batch_host()
            {
                let _ = flush_batch(host, owner, id, staged);
            }
        }
    }

    /// Drop all sessions, caches and queued edits.
    pub fn shutdown(&self) {
        let mut engine = self.lock();
        let players: BTreeSet<String> = {
            let mut players = BTreeSet::new();
            players.extend(engine.sessions.selections.keys().cloned());
            players.extend(engine.sessions.shapes.keys().cloned());
            players.extend(engine.sessions.clipboards.keys().cloned());
            players.extend(engine.sessions.histories.keys().cloned());
            players.extend(engine.sessions.players.keys().cloned());
            players.extend(engine.clippers.keys().cloned());
            players.extend(engine.positions.keys().cloned());
            players.extend(engine.facing.keys().cloned());
            players.extend(engine.wands.keys().cloned());
            players.extend(engine.brushes.keys().cloned());
            players
        };
        for player in &players {
            engine.on_disconnect(player);
        }
        engine.pending.clear();
    }
}

fn player_key(player: PlayerId) -> String {
    player.to_string()
}

/// `sunrise-plugin-sdk` 8.2.0 descriptor for `sunrise-worldedit`.
pub struct WorldEditPlugin {
    meta: PluginMeta,
    service: Arc<WorldEditSdkService>,
    tick_task: Option<FoliaTaskId>,
}

impl WorldEditPlugin {
    pub fn new() -> Self {
        let modules_root = std::env::temp_dir().join("sunrise-worldedit-modules");
        Self::with_service(Arc::new(WorldEditSdkService::new(modules_root)))
    }

    pub fn with_service(service: Arc<WorldEditSdkService>) -> Self {
        Self {
            meta: PluginMeta::new(PLUGIN_NAME, env!("CARGO_PKG_VERSION"))
                .with_api_version(ApiVersion::new(8, 0)),
            service,
            tick_task: None,
        }
    }

    pub fn service(&self) -> Arc<WorldEditSdkService> {
        Arc::clone(&self.service)
    }
}

impl Default for WorldEditPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for WorldEditPlugin {
    fn meta(&self) -> &PluginMeta {
        &self.meta
    }

    fn on_enable(&mut self, ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        let data_dir = ctx.data_dir();
        let root = crate::storage::ensure_data_dir(&data_dir).map_err(|error| {
            SdkError::PluginError(format!("create data dir {}: {error}", data_dir.display()))
        })?;
        let config_path = crate::storage::confined_read_path(&root, Path::new("config.toml"))
            .map_err(|error| SdkError::PluginError(error.to_string()))?;
        let mut config = WorldEditConfig::load(&config_path)
            .map_err(|error| SdkError::PluginError(format!("load config: {error}")))?;
        config.modules_dir = resolve_confined_dir(&root, &config.modules_dir)?;
        config.snapshot_dir = resolve_confined_dir(&root, &config.snapshot_dir)?;
        self.service.configure(config);

        ctx.register_service(Arc::clone(&self.service))?;
        if ctx.server().batch_host().is_some() {
            self.service.adopt_batch_host(ctx.batch_owner());
        } else {
            self.service.clear_batch_host();
        }
        self.service.track_server_worlds(ctx.server());

        let service = Arc::clone(&self.service);
        ctx.subscribe::<PlayerQuitEvent>(EventPriority::Normal, move |event, _server| {
            service.on_quit(event.player);
        });

        subscribe_wand(ctx, Arc::clone(&self.service));

        let service = Arc::clone(&self.service);
        let owner = ctx.folia_owner();
        let task = ctx.server().global_scheduler_mut().run_at_fixed_rate(
            &owner,
            1,
            1,
            Box::new(move |server, _handle| service.tick(server)),
        )?;
        self.tick_task = Some(task);

        register_commands(ctx, Arc::clone(&self.service))
    }

    fn on_disable(&mut self, ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        if let Some(task) = self.tick_task.take() {
            let owner = ctx.folia_owner();
            let _ = ctx.server().global_scheduler_mut().cancel(&owner, task);
        }
        self.service.release_batch_host(ctx.server());
        self.service.set_protection(None);
        self.service.clear_world_uuids();
        self.service.shutdown();
        Ok(())
    }
}

fn subscribe_wand(ctx: &mut PluginContext<'_>, service: Arc<WorldEditSdkService>) {
    ctx.subscribe_cancellable::<PlayerInteractEvent>(
        EventPriority::High,
        false,
        move |event, server| handle_wand_interact(&service, event, server),
    );
}

/// Turn a wand click into a selection corner and swallow the interaction.
fn handle_wand_interact(
    service: &WorldEditSdkService,
    event: &mut PlayerInteractEvent,
    server: &mut dyn ServerContext,
) {
    if event.hand != EquipmentSlot::Hand {
        return;
    }
    let button = match event.action {
        InteractAction::LeftClickBlock => ClickButton::Left,
        InteractAction::RightClickBlock => ClickButton::Right,
        _ => return,
    };
    let Some(pos) = event.clicked_block else {
        return;
    };
    let Some(item) = event.item.as_ref() else {
        return;
    };
    if !service.is_wand_item(&item.material.key().to_string()) {
        return;
    }

    let world = event.world.as_str().to_owned();
    let tick = server.scheduler_mut().current_tick();
    let action = service.wand_click(
        event.player,
        button,
        IVec3::new(pos.x, pos.y, pos.z),
        &world,
        false,
        tick,
    );
    let (label, corner) = match action {
        WandAction::SetPos1(corner) => ("First position", corner),
        WandAction::SetPos2(corner) => ("Second position", corner),
        WandAction::Ignored => return,
    };

    let message = Component::text(format!(
        "{label} set to ({}, {}, {})",
        corner.x, corner.y, corner.z
    ));
    server.with_player(event.player, &mut |player| {
        player.send_component(&message);
    });
    event.set_cancelled(true);
}

fn register_commands(
    ctx: &mut PluginContext<'_>,
    service: Arc<WorldEditSdkService>,
) -> SdkResult<()> {
    let worldedit = Arc::clone(&service);
    ctx.register_command(
        CommandSpec::new("worldedit")
            .alias("we")
            .description("Run a WorldEdit command")
            .usage("/worldedit <command> [args...]")
            .arg(ArgSpec::optional("command").with_type(ArgumentType::GreedyString)),
        Box::new(move |context, server, sink| {
            let input = worldedit_input(context.args);
            run(&worldedit, context.actor, server, &input, sink)
        }),
    )?;

    let core_commands = [
        ("pos1", "//pos1", "Set the first WorldEdit selection corner"),
        (
            "pos2",
            "//pos2",
            "Set the second WorldEdit selection corner",
        ),
        ("wand", "//wand", "Receive the WorldEdit selection wand"),
        ("undo", "//undo", "Undo the last WorldEdit edit"),
    ];
    for (name, engine_command, description) in core_commands {
        let service = Arc::clone(&service);
        ctx.register_command(
            CommandSpec::new(name)
                .description(description)
                .usage(format!("/{name} [args...]"))
                .arg(ArgSpec::optional("arguments").with_type(ArgumentType::GreedyString)),
            Box::new(move |context, server, sink| {
                let input = if context.args.is_empty() {
                    engine_command.to_owned()
                } else {
                    format!("{engine_command} {}", context.args.join(" "))
                };
                run(&service, context.actor, server, &input, sink)
            }),
        )?;
    }
    Ok(())
}

fn worldedit_input(args: &[String]) -> String {
    if args.is_empty() {
        return "//help".to_owned();
    }
    let joined = args.join(" ");
    if joined.starts_with("//") {
        joined
    } else if let Some(rest) = joined.strip_prefix('/') {
        format!("//{rest}")
    } else {
        format!("//{joined}")
    }
}

fn run(
    service: &WorldEditSdkService,
    actor: &CommandActor,
    server: &mut dyn ServerContext,
    input: &str,
    sink: &mut dyn sunrise_plugin_sdk::actor::MessageSink,
) -> CommandResult {
    let Some(world_id) = resolve_world(actor, server) else {
        return CommandResult::Error("no world is available".to_owned());
    };
    if let Err(error) = service.check_world_uuid(server, &world_id) {
        return CommandResult::Error(error);
    }
    let player = actor
        .player_id()
        .map(player_key)
        .unwrap_or_else(|| "CONSOLE".to_owned());
    let location = actor.location().cloned();
    let allowed: HashSet<&'static str> = crate::PERMISSIONS
        .iter()
        .copied()
        .filter(|node| actor.has_permission(server.permissions(), node))
        .collect();
    let permit = SnapshotPermit { allowed: &allowed };

    let batch_owner = service.batch_owner();
    let mut staged = if batch_owner.is_some() && server.batch_host().is_some() {
        Some(HashMap::new())
    } else {
        None
    };
    let mut messages = Vec::new();
    let mut error = None;
    let protection = service.protection();
    let handled = server.with_world(&world_id, &mut |world| {
        let mut engine = service.lock();
        if let Some(location) = &location {
            engine.set_player_pose(
                &player,
                IVec3::new(
                    location.x.floor() as i32,
                    location.y.floor() as i32,
                    location.z.floor() as i32,
                ),
            );
            engine.set_player_facing(&player, location.yaw);
        }
        let result = if let Some(staged) = staged.as_mut() {
            let mut adapter = SdkStagedAdapter {
                world,
                staged,
                protection: protection.clone(),
            };
            engine.execute(&player, input, &permit, &mut adapter, &mut messages)
        } else {
            let mut adapter = SdkWorldAdapter {
                world,
                protection: protection.clone(),
            };
            engine.execute(&player, input, &permit, &mut adapter, &mut messages)
        };
        if let Err(err) = result {
            error = Some(err);
        }
    });

    if !handled {
        return CommandResult::Error(format!("world {world_id} is not loaded"));
    }
    if let Some(err) = error {
        return error_result(err);
    }
    if let (Some(owner), Some(staged)) = (batch_owner.as_ref(), staged.as_ref())
        && !staged.is_empty()
    {
        let Some(host) = server.batch_host() else {
            return CommandResult::Error("batch host unavailable".to_owned());
        };
        if let Err(err) = flush_batch(host, owner, world_id, staged) {
            return CommandResult::Error(err.to_string());
        }
    }
    if input.trim() == "//wand" {
        give_wand_item(service, actor, server);
    }

    // Every reply already reached `out`; the engine's response record repeats them.
    if messages.is_empty() {
        return CommandResult::Ok(None);
    }
    for message in &messages {
        sink.send_message(message);
    }
    CommandResult::Ok(Some(messages.join("\n")))
}

fn give_wand_item(
    service: &WorldEditSdkService,
    actor: &CommandActor,
    server: &mut dyn ServerContext,
) {
    let Some(player_id) = actor.player_id() else {
        return;
    };
    let item = service.lock().wand_item.clone();
    let Ok(material) = MaterialId::parse(&item) else {
        return;
    };
    let Ok(stack) = ItemStack::new(material, 1) else {
        return;
    };
    let mut stack = Some(stack);
    server.with_player(player_id, &mut |player| {
        if let Some(stack) = stack.take() {
            player.inventory_mut().add_item(stack, 64);
        }
    });
}

fn resolve_world(actor: &CommandActor, server: &dyn ServerContext) -> Option<WorldId> {
    if let Some(location) = actor.location() {
        return Some(location.world.clone());
    }
    server.world_ids().into_iter().next()
}

fn error_result(error: WorldEditError) -> CommandResult {
    match error {
        WorldEditError::PermissionDenied(node) => {
            CommandResult::Denied(format!("missing permission {node}"))
        }
        WorldEditError::Usage(message) => CommandResult::Usage(message),
        other => CommandResult::Error(other.to_string()),
    }
}

struct SnapshotPermit<'a> {
    allowed: &'a HashSet<&'static str>,
}

impl Permit for SnapshotPermit<'_> {
    fn allowed(&self, _player: &str, node: &str) -> bool {
        self.allowed.contains(node)
    }
}

struct SdkWorldAdapter<'a> {
    world: &'a mut dyn SdkWorld,
    protection: Option<Arc<dyn ProtectionCheck>>,
}

impl MaskContext for SdkWorldAdapter<'_> {
    fn has_tag(&self, state: &ParsedState, tag: &str) -> bool {
        BuiltinMaskContext.has_tag(state, tag)
    }

    fn is_solid(&self, state: &ParsedState) -> Option<bool> {
        BuiltinMaskContext.is_solid(state)
    }

    fn is_liquid(&self, state: &ParsedState) -> Option<bool> {
        BuiltinMaskContext.is_liquid(state)
    }

    fn is_opaque(&self, state: &ParsedState) -> Option<bool> {
        BuiltinMaskContext.is_opaque(state)
    }
}

impl WorldEditWorld for SdkWorldAdapter<'_> {
    fn world_id(&self) -> &str {
        self.world.id().as_str()
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        Some(canonical_state(&self.world.get_block(block_pos(pos))))
    }

    fn block_nbt(&self, _pos: IVec3) -> Option<Nbt> {
        None
    }

    fn set_block(&mut self, pos: IVec3, state: &str, _nbt: Option<&Nbt>) -> crate::Result<()> {
        let sdk_state = parse_sdk_state(state)?;
        self.world
            .set_block(block_pos(pos), sdk_state)
            .map_err(|err| WorldEditError::Io(err.to_string()))
    }

    fn protection(&self) -> Option<&dyn ProtectionCheck> {
        self.protection.as_deref()
    }

    fn is_chunk_loaded(&self, chunk: (i32, i32)) -> bool {
        self.world.is_chunk_loaded(ChunkPos::new(chunk.0, chunk.1))
    }
}

struct SdkStagedAdapter<'a> {
    world: &'a mut dyn SdkWorld,
    staged: &'a mut HashMap<IVec3, SdkBlockState>,
    protection: Option<Arc<dyn ProtectionCheck>>,
}

impl MaskContext for SdkStagedAdapter<'_> {
    fn has_tag(&self, state: &ParsedState, tag: &str) -> bool {
        BuiltinMaskContext.has_tag(state, tag)
    }

    fn is_solid(&self, state: &ParsedState) -> Option<bool> {
        BuiltinMaskContext.is_solid(state)
    }

    fn is_liquid(&self, state: &ParsedState) -> Option<bool> {
        BuiltinMaskContext.is_liquid(state)
    }

    fn is_opaque(&self, state: &ParsedState) -> Option<bool> {
        BuiltinMaskContext.is_opaque(state)
    }
}

impl WorldEditWorld for SdkStagedAdapter<'_> {
    fn world_id(&self) -> &str {
        self.world.id().as_str()
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        if let Some(state) = self.staged.get(&pos) {
            return Some(canonical_state(state));
        }
        Some(canonical_state(&self.world.get_block(block_pos(pos))))
    }

    fn block_nbt(&self, _pos: IVec3) -> Option<Nbt> {
        None
    }

    fn set_block(&mut self, pos: IVec3, state: &str, _nbt: Option<&Nbt>) -> crate::Result<()> {
        let parsed = parse_sdk_state(state)?;
        self.staged.insert(pos, parsed);
        Ok(())
    }

    fn write_batch(&mut self, changes: &[BlockChange]) -> crate::Result<usize> {
        for change in changes {
            let state = change
                .after
                .as_ref()
                .map(|block| block.state.as_str())
                .unwrap_or("minecraft:air");
            let parsed = parse_sdk_state(state)?;
            self.staged.insert(change.pos, parsed);
        }
        Ok(changes.len())
    }

    fn protection(&self) -> Option<&dyn ProtectionCheck> {
        self.protection.as_deref()
    }

    fn is_chunk_loaded(&self, chunk: (i32, i32)) -> bool {
        self.world.is_chunk_loaded(ChunkPos::new(chunk.0, chunk.1))
    }
}

fn parse_sdk_state(state: &str) -> crate::Result<SdkBlockState> {
    let parsed = crate::pattern::parse_block_state(state)?;
    let material =
        MaterialId::parse(&parsed.name).map_err(|err| WorldEditError::Parse(err.to_string()))?;
    let mut sdk_state = SdkBlockState::new(material);
    sdk_state.properties = parsed.properties;
    Ok(sdk_state)
}

fn flush_batch(
    host: &mut dyn BatchHost,
    owner: &BatchOwner,
    world_id: WorldId,
    staged: &HashMap<IVec3, SdkBlockState>,
) -> SdkResult<()> {
    let mut positions = staged.keys();
    let Some(first) = positions.next() else {
        return Ok(());
    };
    let (mut min, mut max) = (*first, *first);
    for pos in positions {
        min = min.min(*pos);
        max = max.max(*pos);
    }
    let region = BatchRegion::new(world_id, block_pos(min), block_pos(max))?;
    let mut options = BatchOptions::default();
    options.replace_block_entities = true;
    let mut handle = host.open_batch(owner, region, options)?;
    for (pos, state) in staged {
        handle.set_block(block_pos(*pos), state.clone())?;
    }
    host.flush_batch(owner, handle)?;
    Ok(())
}

fn resolve_confined_dir(root: &Path, configured: &Path) -> SdkResult<std::path::PathBuf> {
    let relative = if configured.is_absolute() {
        configured.strip_prefix(root).map_err(|_| {
            SdkError::PluginError(format!(
                "configured directory {} escapes the plugin data dir",
                configured.display()
            ))
        })?
    } else {
        configured
    };
    if relative.as_os_str().is_empty() {
        return Err(SdkError::PluginError(
            "configured directory must not be the plugin data dir itself".to_owned(),
        ));
    }
    crate::storage::confined_dir(root, relative)
        .map_err(|error| SdkError::PluginError(format!("confine directory: {error}")))
}

fn resolve_world_uuid(host_uuid: Option<WorldUuid>, world_id: &WorldId) -> WorldUuid {
    host_uuid.unwrap_or_else(|| WorldUuid::for_world_id(world_id))
}

fn block_pos(pos: IVec3) -> BlockPos {
    BlockPos::new(pos.x, pos.y, pos.z)
}

fn canonical_state(state: &SdkBlockState) -> String {
    let mut text = state.material.key().to_string();
    if !state.properties.is_empty() {
        text.push('[');
        for (index, (key, value)) in state.properties.iter().enumerate() {
            if index > 0 {
                text.push(',');
            }
            text.push_str(key);
            text.push('=');
            text.push_str(value);
        }
        text.push(']');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_world_uuid_falls_back_to_deterministic_world_id_uuid() {
        let world = WorldId::new("overworld").unwrap();
        assert_eq!(
            resolve_world_uuid(None, &world),
            WorldUuid::for_world_id(&world)
        );
        let host_uuid = WorldUuid::new(0x1234_5678_9abc_def0);
        assert_eq!(resolve_world_uuid(Some(host_uuid), &world), host_uuid);
    }
}
