//! `sunrise-plugin-sdk` v3.3.0 host binding for the WorldEdit engine.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use glam::IVec3;
use sunrise_plugin_sdk::actor::CommandActor;
use sunrise_plugin_sdk::brigadier::ArgumentType;
use sunrise_plugin_sdk::command::{ArgSpec, CommandSpec};
use sunrise_plugin_sdk::error::SdkResult;
use sunrise_plugin_sdk::event::EventPriority;
use sunrise_plugin_sdk::events::player::PlayerQuitEvent;
use sunrise_plugin_sdk::identity::{PlayerId, WorldId};
use sunrise_plugin_sdk::item::MaterialId;
use sunrise_plugin_sdk::manager::{Plugin, PluginContext};
use sunrise_plugin_sdk::plugin::{CommandResult, PluginMeta};
use sunrise_plugin_sdk::server::ServerContext;
use sunrise_plugin_sdk::spatial::{BlockPos, ChunkPos};
use sunrise_plugin_sdk::world::{BlockState as SdkBlockState, World as SdkWorld};

use crate::commands::{Permit, WorldEditService};
use crate::error::WorldEditError;
use crate::types::{BuiltinMaskContext, MaskContext, Nbt, ParsedState};
use crate::world::WorldEditWorld;

/// The plugin manifest name used by the SDK manager.
pub const PLUGIN_NAME: &str = "sunrise-worldedit";

/// Thread-safe facade over [`WorldEditService`] shared with the command handlers.
pub struct WorldEditSdkService {
    engine: Mutex<WorldEditService>,
}

impl WorldEditSdkService {
    pub fn new(modules_root: impl AsRef<Path>) -> Self {
        Self {
            engine: Mutex::new(WorldEditService::new(modules_root)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, WorldEditService> {
        self.engine.lock().unwrap_or_else(PoisonError::into_inner)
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

/// `sunrise-plugin-sdk` v3.3.0 descriptor for `sunrise-worldedit`.
pub struct WorldEditPlugin {
    meta: PluginMeta,
    service: Arc<WorldEditSdkService>,
}

impl WorldEditPlugin {
    pub fn new() -> Self {
        let modules_root = std::env::temp_dir().join("sunrise-worldedit-modules");
        Self::with_service(Arc::new(WorldEditSdkService::new(modules_root)))
    }

    pub fn with_service(service: Arc<WorldEditSdkService>) -> Self {
        Self {
            meta: PluginMeta::new(PLUGIN_NAME, env!("CARGO_PKG_VERSION")),
            service,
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
        ctx.register_service(Arc::clone(&self.service))?;

        let service = Arc::clone(&self.service);
        ctx.subscribe::<PlayerQuitEvent>(EventPriority::Normal, move |event, _server| {
            service.on_quit(event.player);
        });

        register_commands(ctx, Arc::clone(&self.service))
    }

    fn on_disable(&mut self, _ctx: &mut PluginContext<'_>) -> SdkResult<()> {
        self.service.shutdown();
        Ok(())
    }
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

    let mut messages = Vec::new();
    let mut response = None;
    let mut error = None;
    let handled = server.with_world(&world_id, &mut |world| {
        let mut adapter = SdkWorldAdapter { world };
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
        match engine.execute(&player, input, &permit, &mut adapter, &mut messages) {
            Ok(outcome) => response = Some(outcome),
            Err(err) => error = Some(err),
        }
    });

    if !handled {
        return CommandResult::Error(format!("world {world_id} is not loaded"));
    }
    if let Some(err) = error {
        return error_result(err);
    }

    let mut output = response
        .map(|response| response.messages)
        .unwrap_or_default();
    output.extend(messages);
    if output.is_empty() {
        return CommandResult::Ok(None);
    }
    for message in &output {
        sink.send_message(message);
    }
    CommandResult::Ok(Some(output.join("\n")))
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
        let parsed = crate::pattern::parse_block_state(state)?;
        let material = MaterialId::parse(&parsed.name)
            .map_err(|err| WorldEditError::Parse(err.to_string()))?;
        let mut sdk_state = SdkBlockState::new(material);
        sdk_state.properties = parsed.properties;
        self.world
            .set_block(block_pos(pos), sdk_state)
            .map_err(|err| WorldEditError::Io(err.to_string()))
    }

    fn is_chunk_loaded(&self, chunk: (i32, i32)) -> bool {
        self.world.is_chunk_loaded(ChunkPos::new(chunk.0, chunk.1))
    }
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
