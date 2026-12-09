//! Limit and fast-mode commands.

use crate::error::{Result, WorldEditError};

use super::context::CommandContext;
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//limit",
        &["/limit"],
        &["//limit <blocks>"],
        "sunrise.worldedit.limit",
        limit,
    ),
    CommandSpec::new(
        "//fast",
        &["/fast"],
        &["//fast"],
        "sunrise.worldedit.fast",
        fast,
    ),
];

fn limit(ctx: &mut CommandContext<'_>) -> Result<()> {
    let raw = ctx
        .args
        .first()
        .ok_or_else(|| WorldEditError::Usage("//limit <blocks>".to_owned()))?;
    let limit = raw
        .parse::<u64>()
        .map_err(|_| WorldEditError::Usage("//limit <blocks>".to_owned()))?;
    if limit == 0 {
        ctx.service.limit = None;
        ctx.service.config.max_volume = None;
        ctx.service.engine.max_volume = None;
        ctx.reply("Volume limit disabled");
    } else {
        ctx.service.limit = Some(limit);
        ctx.service.engine.max_volume = Some(limit);
        ctx.reply(format!("Volume limit set to {limit} blocks"));
    }
    Ok(())
}

fn fast(ctx: &mut CommandContext<'_>) -> Result<()> {
    ctx.service.fast = !ctx.service.fast;
    ctx.service.config.fast = ctx.service.fast;
    ctx.reply(if ctx.service.fast {
        "Fast mode enabled"
    } else {
        "Fast mode disabled"
    });
    Ok(())
}
