use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock, RwLock};

use crate::error::{Result, WorldEditError};
use crate::pattern::{parse_mask, parse_pattern};

use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "/cs",
        &[],
        &["/cs <script> [args...]"],
        "sunrise.worldedit.scripting.execute",
        run_script,
    )
    .with_completion(complete_cs),
    CommandSpec::new(
        "/.s",
        &[],
        &["/.s [args...]"],
        "sunrise.worldedit.scripting.execute",
        rerun_last_script,
    ),
];

pub type ScriptHandler =
    Arc<dyn Fn(&mut CommandContext<'_>, &[String]) -> Result<()> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct LastScript {
    name: String,
    args: Vec<String>,
}

const BUILTIN_SCRIPTS: &[&str] = &["echo", "fill", "set"];

fn custom_registry() -> &'static RwLock<BTreeMap<String, ScriptHandler>> {
    static REGISTRY: OnceLock<RwLock<BTreeMap<String, ScriptHandler>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn last_scripts() -> &'static RwLock<HashMap<String, LastScript>> {
    static LAST: OnceLock<RwLock<HashMap<String, LastScript>>> = OnceLock::new();
    LAST.get_or_init(|| RwLock::new(HashMap::new()))
}

fn normalize_script_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WorldEditError::Usage("/cs <script> [args...]".to_owned()));
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return Err(WorldEditError::Usage(format!(
            "invalid script name '{trimmed}'"
        )));
    }
    let lowered = trimmed.to_ascii_lowercase();
    let stripped = lowered.strip_suffix(".js").unwrap_or(&lowered);
    if stripped.is_empty() {
        return Err(WorldEditError::Usage(format!(
            "invalid script name '{trimmed}'"
        )));
    }
    Ok(stripped.to_owned())
}

pub fn register_script(name: impl AsRef<str>, handler: ScriptHandler) -> Result<()> {
    let normalized = normalize_script_name(name.as_ref())?;
    let mut guard = custom_registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert(normalized, handler);
    Ok(())
}

pub fn unregister_script(name: &str) -> bool {
    let Ok(normalized) = normalize_script_name(name) else {
        return false;
    };
    let mut guard = custom_registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(&normalized).is_some()
}

pub fn list_scripts() -> Vec<String> {
    let mut names: Vec<String> = BUILTIN_SCRIPTS.iter().map(|s| (*s).to_owned()).collect();
    let guard = custom_registry()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for key in guard.keys() {
        if !names.contains(key) {
            names.push(key.clone());
        }
    }
    names.sort();
    names
}

pub fn clear_last_script(player: &str) {
    let mut guard = last_scripts()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.remove(player);
}

fn require_scripting(ctx: &CommandContext<'_>) -> Result<()> {
    let caps = ctx.world.capabilities();
    caps.require("scripting", caps.scripting)?;
    if !ctx.service.config.scripting {
        return Err(WorldEditError::CapabilityUnavailable(
            "scripting".to_owned(),
        ));
    }
    Ok(())
}

fn execute_named_script(ctx: &mut CommandContext<'_>, name: &str, args: &[String]) -> Result<()> {
    let custom = {
        let guard = custom_registry()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(name).cloned()
    };
    if let Some(handler) = custom {
        return handler(ctx, args);
    }

    match name {
        "echo" => builtin_echo(ctx, args),
        "set" => builtin_set(ctx, args),
        "fill" => builtin_fill(ctx, args),
        _ => Err(WorldEditError::NotFound(format!("script '{name}'"))),
    }
}

fn builtin_echo(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    ctx.reply(args.join(" "));
    Ok(())
}

fn builtin_set(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    if args.len() != 1 {
        return Err(WorldEditError::Usage("/cs set <pattern>".to_owned()));
    }
    let pattern = parse_pattern(&args[0])?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let job = ctx
        .service
        .engine
        .replace(ctx.world, &selection, None, &pattern, "cs:set")?;
    ctx.queue_or_run(job, true)?;
    Ok(())
}

fn builtin_fill(ctx: &mut CommandContext<'_>, args: &[String]) -> Result<()> {
    if args.len() != 1 {
        return Err(WorldEditError::Usage("/cs fill <pattern>".to_owned()));
    }
    let pattern = parse_pattern(&args[0])?;
    let air_mask = parse_mask("air")?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let job =
        ctx.service
            .engine
            .replace(ctx.world, &selection, Some(&air_mask), &pattern, "cs:fill")?;
    ctx.queue_or_run(job, true)?;
    Ok(())
}

fn record_last_script(player: &str, name: String, args: Vec<String>) {
    let mut guard = last_scripts()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.insert(player.to_owned(), LastScript { name, args });
}

fn run_script(ctx: &mut CommandContext<'_>) -> Result<()> {
    require_scripting(ctx)?;
    let Some(raw_name) = ctx.args.first().map(String::as_str) else {
        return Err(WorldEditError::Usage("/cs <script> [args...]".to_owned()));
    };
    let name = normalize_script_name(raw_name)?;
    let script_args = ctx.args[1..].to_vec();
    execute_named_script(ctx, &name, &script_args)?;
    record_last_script(ctx.player, name, script_args);
    Ok(())
}

fn rerun_last_script(ctx: &mut CommandContext<'_>) -> Result<()> {
    require_scripting(ctx)?;
    let previous = {
        let guard = last_scripts()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(ctx.player).cloned()
    };
    let Some(last) = previous else {
        return Err(WorldEditError::Usage(
            "no previous script to run; use /cs <script> [args...] first".to_owned(),
        ));
    };
    let effective_args = if ctx.args.is_empty() {
        last.args
    } else {
        ctx.args.to_vec()
    };
    execute_named_script(ctx, &last.name, &effective_args)?;
    record_last_script(ctx.player, last.name, effective_args);
    Ok(())
}

fn complete_cs(ctx: &CompletionContext<'_>) -> Vec<String> {
    if ctx.arg_index != 0 {
        return Vec::new();
    }
    let scripts = list_scripts();
    let refs: Vec<&str> = scripts.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    push_prefix(&mut out, &refs, ctx.current);
    finish(out)
}
