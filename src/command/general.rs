//! General commands: the wand, help, `/worldedit` and the host-independent
//! administration commands.
//!
//! # Session state
//!
//! Several WorldEdit commands keep state on the player's session (the global
//! mask, the placement mode, the draw-selection flag, the world override and
//! the timezone). [`crate::types::SessionStore`] has no field for them and
//! `types.rs` is outside this family's ownership, so the state lives in this
//! module in a process-wide, per-player map ([`state_store`]). It is keyed by
//! the player name only, so a host that wants the state cleared on logout must
//! call [`forget_player`] (the service's `on_disconnect` cannot reach this
//! module yet). The proper home is a
//! `SessionStore::general: HashMap<String, GeneralSessionState>` field.
//!
//! Commands whose semantics need engine/platform support that does not exist
//! yet return [`WorldEditError::CapabilityUnavailable`] and name the missing
//! API instead of pretending to have applied the state:
//!
//! * `/worldedit reload` needs the config file path on the service
//!   (`WorldEditService::config_path: Option<PathBuf>`).
//! * `//world <world>` needs a per-player world handle the host can swap
//!   (`WorldEditService::set_player_world`); [`crate::world::WorldEditWorld`]
//!   only exposes one fixed `world_id`.
//! * `/searchitem` and `//registry` need a registry source on the world
//!   (`WorldEditWorld::block_names`/`item_names`, or a `RegistrySource` trait).
//! * `//perf <sideEffect> <state>` needs per-side-effect switches on
//!   [`crate::editor::EditEngine`]; the no-argument report works.
//! * `/worldedit report -p` needs a configured paste service.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::error::{Result, WorldEditError};
use crate::pattern::parse_mask;
use crate::types::{BlockMask, PlacementMode, ReorderMode};
use crate::wand::WandState;

use super::args::AxisDirection;
use super::completion::{push_directions, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::{self, CommandSpec, Permit};

/// Number of commands listed by one `//help` page.
pub(crate) const HELP_PAGE_SIZE: usize = 10;

/// Registry names `//registry` accepts. Listing their contents needs a
/// platform registry source (see the module docs).
pub(crate) const REGISTRY_NAMES: &[&str] = &[
    "attributes",
    "biomes",
    "blocks",
    "block_entity_types",
    "damage_types",
    "enchantments",
    "entities",
    "entity_types",
    "fluids",
    "items",
    "particles",
    "recipes",
    "sounds",
];

/// Mask keywords `//gmask` completion offers; the full mask language also
/// accepts block ids, tags and expressions (see [`crate::pattern::parse_mask`]).
pub(crate) const MASK_KEYWORDS: &[&str] = &[
    "#existing",
    "#solid",
    "#liquid",
    "#opaque",
    "#air",
    "#logs",
    "#leaves",
    "*",
];

const WORLDEDIT_SUBCOMMANDS: &[&str] = &[
    "help", "version", "ver", "trace", "reload", "cui", "tz", "report",
];

const PLACEMENT_TYPES: &[&str] = &["player", "pos1", "min", "max", "world", "here"];
const REORDER_MODES: &[&str] = &["fast", "multi", "none"];
const WATCHDOG_MODES: &[&str] = &["active", "idle", "off"];

/// The permission nodes this family needs.
///
/// [`crate::PERMISSIONS`] lives in `src/lib.rs`, which this family does not own.
/// The registry does not require pre-listing, so these strings are registered
/// with the command specs directly; this list is what `lib.rs` should add.
///
/// Only the node on the [`CommandSpec`] is enforced by
/// [`crate::WorldEditService::execute`]. `/worldedit` is one registry entry, so
/// every subcommand shares `sunrise.worldedit.help`; enforcing the individual
/// subcommand nodes below needs a permit on `CommandContext`.
pub const REQUIRED_PERMISSIONS: &[&str] = &[
    "sunrise.worldedit.help",
    "sunrise.worldedit.version",
    "sunrise.worldedit.reload",
    "sunrise.worldedit.trace",
    "sunrise.worldedit.report",
    "sunrise.worldedit.tz",
    "sunrise.worldedit.cui",
    "sunrise.worldedit.timeout",
    "sunrise.worldedit.perf",
    "sunrise.worldedit.reorder",
    "sunrise.worldedit.drawsel",
    "sunrise.worldedit.world",
    "sunrise.worldedit.global-mask",
    "sunrise.worldedit.toggleplace",
    "sunrise.worldedit.placement",
    "sunrise.worldedit.searchitem",
    "sunrise.worldedit.registry",
    "sunrise.worldedit.watchdog",
];

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//wand",
        &["/wand"],
        &["//wand"],
        "sunrise.worldedit.wand",
        wand,
    ),
    CommandSpec::new(
        "//help",
        &["/help"],
        &["//help [page]", "//help [command]"],
        "sunrise.worldedit.help",
        help,
    )
    .with_completion(complete_help),
    CommandSpec::new(
        "//worldedit",
        &["/worldedit", "/we", "//we"],
        &["/worldedit <help|version|trace|reload|cui|tz|report>"],
        "sunrise.worldedit.help",
        worldedit,
    )
    .with_completion(complete_worldedit),
    CommandSpec::new(
        "//timeout",
        &["/timeout"],
        &["//timeout [ticks]"],
        "sunrise.worldedit.timeout",
        timeout,
    ),
    CommandSpec::new(
        "//perf",
        &["/perf"],
        &["//perf [-h] [sideEffect] [newState]"],
        "sunrise.worldedit.perf",
        perf,
    ),
    CommandSpec::new(
        "//reorder",
        &["/reorder"],
        &["//reorder [fast|multi|none]"],
        "sunrise.worldedit.reorder",
        reorder,
    )
    .with_completion(complete_reorder),
    CommandSpec::new(
        "//drawsel",
        &["/drawsel"],
        &["//drawsel [true|false]"],
        "sunrise.worldedit.drawsel",
        drawsel,
    )
    .with_completion(complete_bool),
    CommandSpec::new(
        "//world",
        &["/world"],
        &["//world [world]"],
        "sunrise.worldedit.world",
        world,
    )
    .with_completion(complete_world),
    CommandSpec::new(
        "//gmask",
        &["/gmask"],
        &["//gmask [mask]"],
        "sunrise.worldedit.global-mask",
        gmask,
    )
    .with_completion(complete_gmask),
    CommandSpec::new(
        "//toggleplace",
        &["/toggleplace"],
        &["//toggleplace"],
        "sunrise.worldedit.toggleplace",
        toggleplace,
    ),
    CommandSpec::new(
        "//placement",
        &["/placement"],
        &["//placement <player|pos1|min|max|world|here> [multiplier] [offset]"],
        "sunrise.worldedit.placement",
        placement,
    )
    .with_completion(complete_placement),
    CommandSpec::new(
        "//searchitem",
        &["/searchitem", "//l", "//search"],
        &["//searchitem [-b] [-i] [-p <page>] <query...>"],
        "sunrise.worldedit.searchitem",
        searchitem,
    )
    .with_completion(complete_searchitem),
    CommandSpec::new(
        "//registry",
        &["/registry"],
        &["//registry <registry> [-p <page>] [query...]"],
        "sunrise.worldedit.registry",
        registry_command,
    )
    .with_completion(complete_registry),
    CommandSpec::new(
        "//watchdog",
        &["/watchdog"],
        &["//watchdog [active|idle|off]"],
        "sunrise.worldedit.watchdog",
        watchdog,
    )
    .with_completion(complete_watchdog),
];

// ---------------------------------------------------------------------------
// Per-player general state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlacementType {
    Player,
    Pos1,
    Min,
    Max,
    World,
    Here,
}

impl PlacementType {
    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "player" => Some(Self::Player),
            "pos1" => Some(Self::Pos1),
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            "world" => Some(Self::World),
            "here" => Some(Self::Here),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::Pos1 => "pos1",
            Self::Min => "min",
            Self::Max => "max",
            Self::World => "world",
            Self::Here => "here",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlacementSetting {
    kind: PlacementType,
    multiplier: u32,
    offset: Option<AxisDirection>,
}

impl Default for PlacementSetting {
    fn default() -> Self {
        Self {
            kind: PlacementType::Player,
            multiplier: 1,
            offset: None,
        }
    }
}

impl PlacementSetting {
    fn describe(self) -> String {
        match self.offset {
            Some(offset) => format!(
                "{} x{} toward {}",
                self.kind.label(),
                self.multiplier,
                direction_label(offset)
            ),
            None => self.kind.label().to_owned(),
        }
    }
}

fn parse_reorder_mode(value: &str) -> Option<ReorderMode> {
    match value.to_ascii_lowercase().as_str() {
        "fast" => Some(ReorderMode::Fast),
        "multi" | "multi-stage" | "multistage" => Some(ReorderMode::MultiStage),
        "none" => Some(ReorderMode::None),
        _ => None,
    }
}

fn reorder_mode_label(mode: ReorderMode) -> &'static str {
    match mode {
        ReorderMode::Fast => "fast",
        ReorderMode::MultiStage => "multi",
        ReorderMode::None => "none",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WatchdogMode {
    #[default]
    Active,
    Idle,
    Off,
}

impl WatchdogMode {
    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "active" | "on" | "enabled" => Some(Self::Active),
            "idle" => Some(Self::Idle),
            "off" | "disabled" | "none" => Some(Self::Off),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Idle => "idle",
            Self::Off => "off",
        }
    }
}

#[derive(Clone, Debug)]
struct GeneralState {
    draw_selection: bool,
    placement: PlacementSetting,
    global_mask: Option<BlockMask>,
    reorder: ReorderMode,
    watchdog: WatchdogMode,
    trace: bool,
    timezone: Option<String>,
    timeout_ticks: Option<u64>,
}

impl Default for GeneralState {
    fn default() -> Self {
        Self {
            draw_selection: true,
            placement: PlacementSetting::default(),
            global_mask: None,
            reorder: ReorderMode::default(),
            watchdog: WatchdogMode::default(),
            trace: false,
            timezone: None,
            timeout_ticks: None,
        }
    }
}

fn state_store() -> &'static Mutex<HashMap<String, GeneralState>> {
    static STORE: OnceLock<Mutex<HashMap<String, GeneralState>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_state() -> MutexGuard<'static, HashMap<String, GeneralState>> {
    state_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_state<R>(player: &str, f: impl FnOnce(&mut GeneralState) -> R) -> R {
    let mut store = lock_state();
    f(store.entry(player.to_owned()).or_default())
}

/// Drop the general session state of a player.
///
/// Hosts should call this from the same place they call
/// [`crate::WorldEditService::on_disconnect`]; the service cannot reach this
/// module until the state moves into `SessionStore`.
pub fn forget_player(player: &str) {
    lock_state().remove(player);
}

/// The global mask stored by the last `//gmask` of this player.
pub fn global_mask(player: &str) -> Option<BlockMask> {
    with_state(player, |state| state.global_mask.clone())
}

/// The placement setting of this player, as `//placement` reports it.
pub fn placement_label(player: &str) -> String {
    with_state(player, |state| state.placement.describe())
}

/// Whether `//drawsel` currently draws this player's selection.
pub fn draw_selection(player: &str) -> bool {
    with_state(player, |state| state.draw_selection)
}

/// The reorder mode selected by `//reorder`.
pub fn reorder_mode(player: &str) -> &'static str {
    with_state(player, |state| reorder_mode_label(state.reorder))
}

/// The per-player watchdog hook mode (`"active"`, `"idle"` or `"off"`).
pub fn watchdog_mode(player: &str) -> &'static str {
    with_state(player, |state| state.watchdog.label())
}

/// Whether `/worldedit trace` is on for this player.
pub fn trace_enabled(player: &str) -> bool {
    with_state(player, |state| state.trace)
}

/// The timezone set by `/worldedit tz`.
pub fn timezone(player: &str) -> Option<String> {
    with_state(player, |state| state.timezone.clone())
}

/// The per-player evaluation timeout in ticks, if `//timeout` set one.
pub fn timeout_ticks(player: &str) -> Option<u64> {
    with_state(player, |state| state.timeout_ticks)
}

// ---------------------------------------------------------------------------
// `//wand`
// ---------------------------------------------------------------------------

fn wand(ctx: &mut CommandContext<'_>) -> Result<()> {
    let mut wand = WandState::new();
    wand.item_id = ctx.service.wand_item.clone();
    ctx.service.wands.insert(ctx.player.to_owned(), wand);
    ctx.reply("Given the WorldEdit wand (wooden axe)");
    Ok(())
}

// ---------------------------------------------------------------------------
// `//help` and `/worldedit help`
// ---------------------------------------------------------------------------

fn help(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    help_args(ctx, &args)
}

fn help_args(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    let mut page = None;
    let mut list_subcommands = false;
    let mut words: Vec<&str> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-p" => {
                index += 1;
                let raw = args.get(index).ok_or_else(|| {
                    WorldEditError::Usage("//help [-p <page>] [command]".to_owned())
                })?;
                page = Some(parse_page(raw, "//help [-p <page>] [command]")?);
            }
            "-s" => list_subcommands = true,
            other
                if other.starts_with('-')
                    && other.len() > 1
                    && !other[1..].starts_with(char::is_numeric) =>
            {
                return Err(WorldEditError::Usage(format!(
                    "unknown //help flag '{other}'; usage: //help [-s] [-p <page>] [command]"
                )));
            }
            other => words.push(other),
        }
        index += 1;
    }

    if !words.is_empty() && page.is_none() {
        // `//help 2` is a page, `//help set` is a command lookup.
        if let Ok(parsed) = words[0].parse::<usize>() {
            page = Some(parsed);
            words.remove(0);
        }
    }

    if !words.is_empty() {
        let query = words.join(" ");
        if list_subcommands {
            if registry::canonical_command(&query) == "//worldedit" {
                ctx.reply("Subcommands of /worldedit:");
                for subcommand in WORLDEDIT_SUBCOMMANDS {
                    ctx.reply(format!("  /worldedit {subcommand}"));
                }
                return Ok(());
            }
            ctx.reply(format!("'{query}' has no subcommands"));
            return Ok(());
        }
        let command = registry::resolve(&query)
            .ok_or_else(|| WorldEditError::Usage(format!("unknown command '{query}'")))?;
        ctx.reply(format!("Help for {}", command.name()));
        ctx.reply("Usages:");
        for usage in command.usages() {
            ctx.reply(format!("  {usage}"));
        }
        if !command.aliases().is_empty() {
            ctx.reply(format!("Aliases: {}", command.aliases().join(", ")));
        }
        ctx.reply(format!("Permission: {}", command.permission()));
        return Ok(());
    }

    let commands = registry::commands();
    let pages = commands.len().div_ceil(HELP_PAGE_SIZE).max(1);
    let page = page.unwrap_or(1);
    if page == 0 || page > pages {
        return Err(WorldEditError::Usage(format!(
            "there is no help page {page} (pages 1..{pages})"
        )));
    }
    let start = (page - 1) * HELP_PAGE_SIZE;
    let end = (start + HELP_PAGE_SIZE).min(commands.len());
    ctx.reply(format!(
        "WorldEdit (Sunrise) commands, page {page}/{pages} ({} commands)",
        commands.len()
    ));
    for command in &commands[start..end] {
        let usage = command.usages().first().copied().unwrap_or(command.name());
        ctx.reply(format!("  {usage}"));
    }
    ctx.reply("Use //help <page> or //help <command>");
    Ok(())
}

// ---------------------------------------------------------------------------
// `/worldedit`
// ---------------------------------------------------------------------------

fn worldedit(ctx: &mut CommandContext<'_>) -> Result<()> {
    let Some(subcommand) = ctx.args.first().map(|value| value.to_ascii_lowercase()) else {
        ctx.reply(
            "WorldEdit (Sunrise) commands: /worldedit <help|version|trace|reload|cui|tz|report>",
        );
        return Ok(());
    };
    let rest = ctx.args[1..].to_vec();
    match subcommand.as_str() {
        "help" => help_args(ctx, &rest),
        "version" | "ver" => version(ctx, &rest),
        "trace" => trace(ctx, &rest),
        "reload" => reload(ctx, &rest),
        "cui" => cui(ctx, &rest),
        "tz" => timezone_command(ctx, &rest),
        "report" => report(ctx, &rest),
        other => Err(WorldEditError::Usage(format!(
            "unknown /worldedit subcommand '{other}'; usage: /worldedit <help|version|trace|reload|cui|tz|report>"
        ))),
    }
}

fn version(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    if !args.is_empty() {
        return Err(WorldEditError::Usage(
            "/worldedit version takes no arguments".to_owned(),
        ));
    }
    ctx.reply(format!(
        "WorldEdit (Sunrise) {} [sunrise-worldedit]",
        env!("CARGO_PKG_VERSION")
    ));
    Ok(())
}

fn trace(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    if args.len() > 1 {
        return Err(WorldEditError::Usage(
            "/worldedit trace [on|off]".to_owned(),
        ));
    }
    let enabled = match args.first().map(|value| value.to_ascii_lowercase()) {
        None => with_state(ctx.player, |state| {
            state.trace = !state.trace;
            state.trace
        }),
        Some(value) => match parse_bool(&value) {
            Some(enabled) => with_state(ctx.player, |state| {
                state.trace = enabled;
                enabled
            }),
            None => {
                return Err(WorldEditError::Usage(
                    "/worldedit trace [on|off]".to_owned(),
                ));
            }
        },
    };
    ctx.reply(format!(
        "Trace hook {}",
        if enabled { "enabled" } else { "disabled" }
    ));
    Ok(())
}

fn reload(_ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    if !args.is_empty() {
        return Err(WorldEditError::Usage(
            "/worldedit reload takes no arguments".to_owned(),
        ));
    }
    Err(WorldEditError::CapabilityUnavailable(
        "configuration reload (WorldEditService does not retain the config file path; add \
         `config_path: Option<PathBuf>` and call WorldEditConfig::load)"
            .to_owned(),
    ))
}

fn cui(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    if args.len() > 1 {
        return Err(WorldEditError::Usage("/worldedit cui [on|off]".to_owned()));
    }
    if let Some(raw) = args.first() {
        match parse_bool(raw) {
            Some(true) => ctx.service.config.cui = true,
            Some(false) => {
                ctx.service.config.cui = false;
                ctx.reply("WorldEditCUI disabled in the config");
                return Ok(());
            }
            None => {
                return Err(WorldEditError::Usage("/worldedit cui [on|off]".to_owned()));
            }
        }
    }
    if !ctx.service.config.cui {
        ctx.reply("WorldEditCUI is disabled in the config");
        return Ok(());
    }
    if ctx.world.capabilities().cui {
        ctx.reply("WorldEditCUI is enabled");
        Ok(())
    } else {
        Err(WorldEditError::CapabilityUnavailable(
            "WorldEditCUI (the host does not advertise PlatformCapabilities::cui)".to_owned(),
        ))
    }
}

fn timezone_command(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    let raw = args
        .first()
        .ok_or_else(|| WorldEditError::Usage("/worldedit tz <timezone>".to_owned()))?;
    if args.len() > 1 {
        return Err(WorldEditError::Usage("/worldedit tz <timezone>".to_owned()));
    }
    if !valid_timezone(raw) {
        return Err(WorldEditError::Usage(format!(
            "unknown timezone '{raw}'; use UTC, a ±HH:MM offset or an Area/City name"
        )));
    }
    with_state(ctx.player, |state| {
        state.timezone = Some(raw.clone());
    });
    ctx.reply(format!("Timezone set to {raw}"));
    Ok(())
}

fn report(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    let mut paste = false;
    for arg in args {
        match arg.as_str() {
            "-p" => paste = true,
            other => {
                return Err(WorldEditError::Usage(format!(
                    "unknown /worldedit report argument '{other}'; usage: /worldedit report [-p]"
                )));
            }
        }
    }
    if paste {
        return Err(WorldEditError::CapabilityUnavailable(
            "report pastebin upload (no paste service is configured)".to_owned(),
        ));
    }
    let capabilities = ctx.world.capabilities();
    let selections = ctx.service.sessions.selections.len();
    let clipboards = ctx.service.sessions.clipboards.len();
    let histories = ctx.service.sessions.histories.len();
    ctx.reply(format!(
        "WorldEdit (Sunrise) {} [sunrise-worldedit]",
        env!("CARGO_PKG_VERSION")
    ));
    ctx.reply(format!(
        "World: {} (data version {})",
        ctx.world.world_id(),
        ctx.world.data_version()
    ));
    ctx.reply(format!(
        "Capabilities: blocks={}, entities={}, biomes={}, chunk_loading={}, batched_writes={}, snapshots={}, cui={}, scripting={}",
        capabilities.blocks,
        capabilities.entities,
        capabilities.biomes,
        capabilities.chunk_loading,
        capabilities.batched_writes,
        capabilities.snapshots,
        capabilities.cui,
        capabilities.scripting,
    ));
    ctx.reply(format!(
        "Limits: max_volume={:?}, effective_limit={:?}, budget_per_tick={}, history_limit={}",
        ctx.service.config.max_volume,
        ctx.effective_limit(),
        ctx.service.engine.budget_per_tick,
        ctx.service.config.history_limit,
    ));
    ctx.reply(format!(
        "State: fast={}, pending_edits={}, selections={selections}, clipboards={clipboards}, histories={histories}",
        ctx.service.fast,
        ctx.service.pending.len(),
    ));
    ctx.reply(format!(
        "Commands: {} registered",
        registry::commands().len()
    ));
    Ok(())
}

// ---------------------------------------------------------------------------
// `//timeout`, `//perf`, `//reorder`, `//drawsel`
// ---------------------------------------------------------------------------

fn timeout(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("//timeout [ticks]".to_owned()));
    }
    let Some(raw) = ctx.args.first() else {
        let session_ms = ctx
            .service
            .sessions
            .player(ctx.player)
            .and_then(|p| p.timeout_ms);
        let current = session_ms
            .map(|ms| format!("{} ticks", ms / 50))
            .unwrap_or_else(|| "default".to_owned());
        ctx.reply(format!(
            "Evaluation timeout: {current} ({} ms)",
            session_ms.unwrap_or(ctx.service.config.script_timeout_ms)
        ));
        return Ok(());
    };
    let ticks = raw
        .parse::<u64>()
        .map_err(|_| WorldEditError::Usage("//timeout [ticks]".to_owned()))?;
    if ticks > 1_200 {
        return Err(WorldEditError::Usage(
            "//timeout [ticks] (at most 1200 ticks / 60 s)".to_owned(),
        ));
    }
    if ticks == 0 {
        ctx.service.sessions.player_mut(ctx.player).timeout_ms = None;
        with_state(ctx.player, |state| state.timeout_ticks = None);
        ctx.reply("Evaluation timeout reset to the server default");
        return Ok(());
    }
    let millis = (ticks * 50).min(60_000);
    ctx.service.config.script_timeout_ms = millis;
    ctx.service.sessions.player_mut(ctx.player).timeout_ms = Some(millis);
    with_state(ctx.player, |state| state.timeout_ticks = Some(ticks));
    ctx.reply(format!(
        "Evaluation timeout set to {ticks} ticks ({millis} ms)"
    ));
    Ok(())
}

fn perf(ctx: &mut CommandContext<'_>) -> Result<()> {
    let mut info_box = false;
    let mut extra = Vec::new();
    for arg in ctx.args {
        match arg.as_str() {
            "-h" => info_box = true,
            other => extra.push(other.to_owned()),
        }
    }
    if !extra.is_empty() {
        return Err(WorldEditError::CapabilityUnavailable(
            "per-side-effect performance switches (EditEngine has no side-effect toggle; \
             only the `//perf [-h]` report is available)"
                .to_owned(),
        ));
    }
    if info_box {
        ctx.reply(
            "//perf reports engine statistics; per-side-effect switches need an EditEngine API",
        );
    }
    ctx.reply(format!(
        "Performance: budget_per_tick={}, pending_edits={}, max_volume={:?}, fast={}, history_limit={}",
        ctx.service.engine.budget_per_tick,
        ctx.service.pending.len(),
        ctx.effective_limit(),
        ctx.service.fast,
        ctx.service.config.history_limit,
    ));
    ctx.reply(format!(
        "Queued blocks: {}",
        ctx.service
            .pending
            .iter()
            .map(|edit| edit.job.history.len())
            .sum::<usize>()
    ));
    Ok(())
}

fn reorder(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage(
            "//reorder [fast|multi|none]".to_owned(),
        ));
    }
    let Some(raw) = ctx.args.first() else {
        let mode = ctx
            .service
            .sessions
            .player(ctx.player)
            .map(|p| p.reorder_mode)
            .unwrap_or_default();
        ctx.reply(format!("Reorder mode: {}", reorder_mode_label(mode)));
        return Ok(());
    };
    let mode = parse_reorder_mode(raw).ok_or_else(|| {
        WorldEditError::Usage(format!(
            "unknown reorder mode '{raw}'; use fast, multi or none"
        ))
    })?;
    ctx.service.sessions.player_mut(ctx.player).reorder_mode = mode;
    with_state(ctx.player, |state| state.reorder = mode);
    ctx.reply(format!("Reorder mode set to {}", reorder_mode_label(mode)));
    Ok(())
}

fn watchdog(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage(
            "//watchdog [active|idle|off]".to_owned(),
        ));
    }
    let Some(raw) = ctx.args.first() else {
        let mode = watchdog_mode(ctx.player);
        ctx.reply(format!("Watchdog hook mode: {mode}"));
        return Ok(());
    };
    let mode = WatchdogMode::parse(raw).ok_or_else(|| {
        WorldEditError::Usage(format!(
            "unknown watchdog mode '{raw}'; use active, idle or off"
        ))
    })?;
    with_state(ctx.player, |state| state.watchdog = mode);
    ctx.reply(format!("Watchdog hook mode set to {}", mode.label()));
    Ok(())
}

fn drawsel(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("//drawsel [true|false]".to_owned()));
    }
    let current = ctx
        .service
        .sessions
        .player(ctx.player)
        .map(|p| p.draw_selection)
        .unwrap_or(true);
    let requested = match ctx.args.first() {
        Some(raw) => parse_bool(raw)
            .ok_or_else(|| WorldEditError::Usage("//drawsel [true|false]".to_owned()))?,
        None => !current,
    };
    ctx.service.sessions.player_mut(ctx.player).draw_selection = requested;
    with_state(ctx.player, |state| state.draw_selection = requested);
    if requested {
        if let Some(selection) = ctx.service.sessions.selection(ctx.player).cloned() {
            ctx.service.visuals.set(ctx.player, selection);
        }
    } else {
        ctx.service.visuals.remove(ctx.player);
    }
    ctx.reply(format!(
        "Selection drawing {}",
        if requested { "enabled" } else { "disabled" }
    ));
    Ok(())
}

// ---------------------------------------------------------------------------
// `//world`, `//gmask`, `//toggleplace`, `//placement`
// ---------------------------------------------------------------------------

fn world(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("//world [world]".to_owned()));
    }
    let current = ctx.world.world_id().to_owned();
    let Some(target) = ctx.args.first() else {
        ctx.reply(format!("Current world: {current}"));
        return Ok(());
    };
    if target.eq_ignore_ascii_case(&current) {
        ctx.reply(format!("Already in {current}"));
        return Ok(());
    }
    Err(WorldEditError::CapabilityUnavailable(format!(
        "world override to '{target}' (WorldEditWorld exposes one fixed world_id per call; \
         the host needs `WorldEditService::set_player_world` / a per-player dimension handle)"
    )))
}

fn gmask(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("//gmask [mask]".to_owned()));
    }
    let Some(raw) = ctx.args.first() else {
        ctx.service.sessions.player_mut(ctx.player).gmask = None;
        with_state(ctx.player, |state| state.global_mask = None);
        ctx.reply("Global mask cleared");
        return Ok(());
    };
    let mask = parse_mask(raw)?;
    ctx.service.sessions.player_mut(ctx.player).gmask = Some(mask.clone());
    with_state(ctx.player, |state| state.global_mask = Some(mask));
    ctx.reply(format!(
        "Global mask set to {raw} (stored; EditEngine does not apply a global mask yet)"
    ));
    Ok(())
}

fn toggleplace(ctx: &mut CommandContext<'_>) -> Result<()> {
    let current = ctx
        .service
        .sessions
        .player(ctx.player)
        .map(|p| p.placement_mode)
        .unwrap_or_default();
    let (next_mode, next_kind) = match current {
        PlacementMode::Pos1 => (PlacementMode::Player, PlacementType::Player),
        PlacementMode::Player => (PlacementMode::Pos1, PlacementType::Pos1),
    };
    ctx.service.sessions.player_mut(ctx.player).placement_mode = next_mode;
    let setting = with_state(ctx.player, |state| {
        state.placement = PlacementSetting {
            kind: next_kind,
            multiplier: 1,
            offset: None,
        };
        state.placement
    });
    ctx.reply(format!("Placement set to {}", setting.describe()));
    Ok(())
}

fn placement(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//placement <player|pos1|min|max|world|here> [multiplier] [offset]";
    let raw_type = ctx
        .args
        .first()
        .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
    let kind = PlacementType::parse(raw_type)
        .ok_or_else(|| WorldEditError::Usage(format!("unknown placement type '{raw_type}'")))?;
    let mut multiplier = 1;
    let mut offset = None;
    match ctx.args.len() {
        1 => {}
        3 => {
            multiplier = ctx.args[1]
                .parse::<u32>()
                .ok()
                .filter(|value| *value > 0)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            offset = Some(
                AxisDirection::parse(&ctx.args[2])
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?,
            );
        }
        _ => return Err(WorldEditError::Usage(usage.to_owned())),
    }
    let setting = PlacementSetting {
        kind,
        multiplier,
        offset,
    };
    ctx.service.sessions.player_mut(ctx.player).placement_mode = match kind {
        PlacementType::Pos1 => PlacementMode::Pos1,
        _ => PlacementMode::Player,
    };
    with_state(ctx.player, |state| state.placement = setting);
    ctx.reply(format!(
        "Placement set to {} (stored for tools that consume placement)",
        setting.describe()
    ));
    Ok(())
}

// ---------------------------------------------------------------------------
// `//searchitem`, `//registry`
// ---------------------------------------------------------------------------

fn searchitem(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//searchitem [-b] [-i] [-p <page>] <query...>";
    let mut blocks_only = false;
    let mut items_only = false;
    let mut page = 1usize;
    let mut query = Vec::new();
    let mut index = 0;
    while index < ctx.args.len() {
        match ctx.args[index].as_str() {
            "-b" => blocks_only = true,
            "-i" => items_only = true,
            "-p" => {
                index += 1;
                let raw = ctx
                    .args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                page = parse_page(raw, usage)?;
            }
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(WorldEditError::Usage(format!(
                    "unknown //searchitem flag '{other}'; usage: {usage}"
                )));
            }
            other => query.push(other),
        }
        index += 1;
    }
    if blocks_only && items_only {
        return Err(WorldEditError::Usage(
            "//searchitem accepts -b or -i, not both".to_owned(),
        ));
    }
    if query.is_empty() {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let _ = page;
    Err(WorldEditError::CapabilityUnavailable(
        "item registry search (WorldEditWorld exposes no block/item registry; add \
         `fn block_names(&self) -> &[String]` / `fn item_names(&self)` or a RegistrySource)"
            .to_owned(),
    ))
}

fn registry_command(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//registry <registry> [-p <page>] [query...]";
    let raw_name = ctx
        .args
        .first()
        .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
    let name = raw_name.to_ascii_lowercase();
    if !REGISTRY_NAMES.contains(&name.as_str()) {
        return Err(WorldEditError::NotFound(format!(
            "registry '{raw_name}' (known: {})",
            REGISTRY_NAMES.join(", ")
        )));
    }
    let mut page = 1usize;
    let mut index = 1;
    while index < ctx.args.len() {
        match ctx.args[index].as_str() {
            "-p" => {
                index += 1;
                let raw = ctx
                    .args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                page = parse_page(raw, usage)?;
            }
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(WorldEditError::Usage(format!(
                    "unknown //registry flag '{other}'; usage: {usage}"
                )));
            }
            _ => {}
        }
        index += 1;
    }
    let _ = page;
    Err(WorldEditError::CapabilityUnavailable(format!(
        "registry listing for '{name}' (WorldEditWorld exposes no registry source)"
    )))
}

// ---------------------------------------------------------------------------
// Completion
// ---------------------------------------------------------------------------

fn complete_help(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index > 0 {
        push_command_names(&mut out, ctx);
        return out;
    }
    push_command_names(&mut out, ctx);
    let pages = registry::commands().len().div_ceil(HELP_PAGE_SIZE).max(1);
    for page in 1..=pages {
        let page = page.to_string();
        if page.starts_with(ctx.current) {
            out.push(page);
        }
    }
    out
}

fn complete_worldedit(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, WORLDEDIT_SUBCOMMANDS, ctx.current);
        return out;
    }
    if ctx
        .tokens
        .get(1)
        .is_some_and(|token| matches!(token.to_ascii_lowercase().as_str(), "help"))
    {
        push_command_names(&mut out, ctx);
    }
    out
}

fn complete_reorder(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, REORDER_MODES, ctx.current);
    }
    out
}

fn complete_watchdog(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, WATCHDOG_MODES, ctx.current);
    }
    out
}

fn complete_bool(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["true", "false"], ctx.current);
    }
    out
}

fn complete_world(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        ctx.push_mounts(&mut out, ctx.current);
        if ctx.current.is_empty() {
            out.push("*".to_owned());
        }
    }
    out
}

fn complete_gmask(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, MASK_KEYWORDS, ctx.current);
    }
    out
}

fn complete_placement(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    match ctx.arg_index {
        0 => push_prefix(&mut out, PLACEMENT_TYPES, ctx.current),
        2 => push_directions(&mut out, ctx.current, false),
        _ => {}
    }
    out
}

fn complete_searchitem(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.current.starts_with('-') {
        push_prefix(&mut out, &["-b", "-i", "-p"], ctx.current);
    }
    out
}

fn complete_registry(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, REGISTRY_NAMES, ctx.current);
    } else if ctx.current.starts_with('-') {
        push_prefix(&mut out, &["-p"], ctx.current);
    }
    out
}

fn push_command_names(out: &mut Vec<String>, ctx: &CompletionContext<'_>) {
    for command in registry::commands() {
        if command.name().starts_with(ctx.current)
            && Permit::allowed(ctx.permit, ctx.player, command.permission())
        {
            out.push(command.name().to_owned());
        }
    }
}

// ---------------------------------------------------------------------------
// Small parsers
// ---------------------------------------------------------------------------

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" | "enable" | "enabled" => Some(true),
        "false" | "off" | "no" | "0" | "disable" | "disabled" => Some(false),
        _ => None,
    }
}

fn parse_page(raw: &str, usage: &str) -> Result<usize> {
    let page = raw
        .parse::<usize>()
        .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
    if page == 0 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok(page)
}

fn direction_label(direction: AxisDirection) -> &'static str {
    match direction {
        AxisDirection::North => "north",
        AxisDirection::South => "south",
        AxisDirection::East => "east",
        AxisDirection::West => "west",
        AxisDirection::Up => "up",
        AxisDirection::Down => "down",
    }
}

/// `UTC`, a `±HH:MM` offset, or an `Area/City`-style IANA name.
///
/// The engine has no timezone database, so this is a shape check; converting
/// the name to an offset is the host's job when it formats snapshots.
fn valid_timezone(raw: &str) -> bool {
    if raw.eq_ignore_ascii_case("utc") || raw.eq_ignore_ascii_case("gmt") {
        return true;
    }
    if let Some(offset) = raw.strip_prefix(['+', '-'])
        && let Some((hours, minutes)) = offset.split_once(':')
        && hours.len() == 2
        && minutes.len() == 2
        && let (Ok(hours), Ok(minutes)) = (hours.parse::<u32>(), minutes.parse::<u32>())
    {
        return hours <= 14 && minutes < 60;
    }
    raw.len() <= 64
        && raw.contains('/')
        && !raw.starts_with('/')
        && !raw.ends_with('/')
        && raw
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '_' | '-' | '+'))
}
