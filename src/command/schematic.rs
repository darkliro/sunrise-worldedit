//! Schematic commands.

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::types::Clipboard;

use super::completion::{SCHEM_SUBCOMMANDS, finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "//schem",
    &["/schem"],
    &["//schem <save|load|list|delete>"],
    "sunrise.worldedit.module",
    schem,
)
.with_completion(complete_schem)];

fn schem(ctx: &mut CommandContext<'_>) -> Result<()> {
    let subcommand = ctx.args.first().map(|arg| arg.to_ascii_lowercase());
    let rest = ctx.args.get(1..).unwrap_or(&[]);
    match subcommand.as_deref() {
        Some("save") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("//schem save <name>".to_owned()))?;
            let mut block = if let Some(clipboard) = ctx.service.sessions.clipboard(ctx.player) {
                clipboard.block.clone()
            } else {
                let selection = ctx.edit_selection(ctx.world.world_id())?;
                ctx.check_volume(&selection)?;
                ctx.service
                    .engine
                    .copy_with_origin(ctx.world, &selection, selection.min())?
                    .block
            };
            block.name = name.clone();
            let path = ctx
                .service
                .modules
                .save_schematic(&block, ctx.world.data_version())?;
            ctx.reply(format!("Saved schematic '{name}' to {}", path.display()));
        }
        Some("load") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("//schem load <name>".to_owned()))?;
            let module = ctx.service.modules.load_schematic(name)?;
            let mut block = (*module).clone();
            block.name = name.clone();
            let cells = block.cell_count();
            let clipboard = Clipboard::with_source_min(
                block,
                IVec3::ZERO,
                IVec3::ZERO,
                ctx.world.world_id().to_owned(),
            );
            ctx.service
                .sessions
                .clipboards
                .insert(ctx.player.to_owned(), clipboard);
            ctx.reply(format!("Loaded schematic '{name}' ({cells} blocks)"));
        }
        Some("list") => {
            let schematics = ctx.service.modules.list()?;
            if schematics.is_empty() {
                ctx.reply("No schematics");
            } else {
                ctx.reply(format!("Schematics: {}", schematics.join(", ")));
            }
        }
        Some("delete") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("//schem delete <name>".to_owned()))?;
            if ctx.service.modules.delete(name)? {
                ctx.reply(format!("Deleted schematic '{name}'"));
            } else {
                return Err(WorldEditError::NotFound(name.clone()));
            }
        }
        _ => {
            return Err(WorldEditError::Usage(
                "//schem <save|load|list|delete>".to_owned(),
            ));
        }
    }
    Ok(())
}

fn complete_schem(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, SCHEM_SUBCOMMANDS, ctx.current);
    } else if ctx.arg_index == 1 {
        let sub = ctx.tokens[1].to_ascii_lowercase();
        if matches!(sub.as_str(), "load" | "delete") {
            ctx.push_modules(&mut out, ctx.current);
        }
    }
    finish(out)
}
