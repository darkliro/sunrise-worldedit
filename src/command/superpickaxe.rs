//! Super-pickaxe commands: toggle and configure the per-player super-pickaxe mode.

use crate::error::{Result, WorldEditError};
use crate::types::SuperPickaxeMode;

use super::args::parse_i32;
use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "/superpickaxe",
    &["/pickaxe", "/sp"],
    &[
        "/superpickaxe",
        "/superpickaxe single",
        "/superpickaxe area <range>",
        "/superpickaxe recursive <range>",
        "/superpickaxe recur <range>",
    ],
    "sunrise.worldedit.superpickaxe",
    superpickaxe,
)
.with_completion(complete_superpickaxe)];

const MAX_SUPERPICKAXE_RANGE: u32 = 5;

fn format_mode(mode: SuperPickaxeMode) -> String {
    match mode {
        SuperPickaxeMode::Single => "single".to_owned(),
        SuperPickaxeMode::Area { range } => format!("area (range {range})"),
        SuperPickaxeMode::Recursive { range } => format!("recursive (range {range})"),
    }
}

fn parse_range(raw: &str, usage: &str) -> Result<u32> {
    let value = parse_i32(raw, usage)?;
    if value < 1 {
        return Err(WorldEditError::Usage(format!(
            "range must be at least 1; usage: {usage}"
        )));
    }
    let range = value as u32;
    if range > MAX_SUPERPICKAXE_RANGE {
        return Err(WorldEditError::Usage(format!(
            "range {range} exceeds maximum {MAX_SUPERPICKAXE_RANGE}"
        )));
    }
    Ok(range)
}

fn superpickaxe(ctx: &mut CommandContext<'_>) -> Result<()> {
    let Some(sub) = ctx.args.first().map(String::as_str) else {
        let state = &mut ctx.service.sessions.player_mut(ctx.player).superpickaxe;
        state.enabled = !state.enabled;
        let enabled = state.enabled;
        let mode = format_mode(state.mode);
        if enabled {
            ctx.reply(format!("Super pickaxe enabled (mode: {mode})"));
        } else {
            ctx.reply("Super pickaxe disabled".to_owned());
        }
        return Ok(());
    };

    match sub.to_ascii_lowercase().as_str() {
        "single" => {
            if ctx.args.len() != 1 {
                return Err(WorldEditError::Usage("/superpickaxe single".to_owned()));
            }
            let state = &mut ctx.service.sessions.player_mut(ctx.player).superpickaxe;
            state.mode = SuperPickaxeMode::Single;
            state.enabled = true;
            ctx.reply("Super pickaxe mode set to single".to_owned());
            Ok(())
        }
        "area" => {
            let usage = "/superpickaxe area <range>";
            if ctx.args.len() != 2 {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            let range = parse_range(&ctx.args[1], usage)?;
            let state = &mut ctx.service.sessions.player_mut(ctx.player).superpickaxe;
            state.mode = SuperPickaxeMode::Area { range };
            state.enabled = true;
            ctx.reply(format!("Super pickaxe mode set to area (range {range})"));
            Ok(())
        }
        "recursive" | "recur" => {
            let usage = "/superpickaxe recursive <range>";
            if ctx.args.len() != 2 {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            let range = parse_range(&ctx.args[1], usage)?;
            let state = &mut ctx.service.sessions.player_mut(ctx.player).superpickaxe;
            state.mode = SuperPickaxeMode::Recursive { range };
            state.enabled = true;
            ctx.reply(format!(
                "Super pickaxe mode set to recursive (range {range})"
            ));
            Ok(())
        }
        other => Err(WorldEditError::Usage(format!(
            "unknown /superpickaxe mode '{other}'; expected single, area or recursive"
        ))),
    }
}

fn complete_superpickaxe(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(
            &mut out,
            &["area", "recur", "recursive", "single"],
            ctx.current,
        );
    }
    finish(out)
}
