//! Module commands: structured builds saved to disk.

use std::sync::Arc;

use crate::error::{Result, WorldEditError};
use crate::modules::inject_module_into_chunk;

use super::args::parse_size;
use super::completion::{MODULE_SUBCOMMANDS, finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "/module",
    &["module"],
    &["/module <new|edit|save|exit|paste|list|delete>"],
    "sunrise.worldedit.module",
    module,
)
.with_completion(complete_module)];

fn module(ctx: &mut CommandContext<'_>) -> Result<()> {
    let subcommand = ctx.args.first().map(|arg| arg.to_ascii_lowercase());
    let rest = ctx.args.get(1..).unwrap_or(&[]);
    match subcommand.as_deref() {
        Some("new") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("/module new <name> [sx sy sz]".to_owned()))?;
            let size = parse_size(&rest[1..])?;
            ctx.service.studio.new_module(ctx.player, name, size)?;
            ctx.reply(format!(
                "Created module '{name}' ({}x{}x{}); select with //pos1 and //pos2, save with /module save",
                size.x, size.y, size.z
            ));
        }
        Some("edit") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("/module edit <name>".to_owned()))?;
            let module = ctx.service.modules.load(name)?;
            ctx.service.studio.edit(ctx.player, &module)?;
            ctx.reply(format!("Editing module '{name}'"));
        }
        Some("save") => {
            let service = &*ctx.service;
            let module = service.studio.save(ctx.player, &service.modules)?;
            let path = service.modules.module_path(&module.name);
            ctx.reply(format!(
                "Saved module '{}' to {}",
                module.name,
                path.display()
            ));
        }
        Some("exit") => match ctx.service.studio.exit(ctx.player) {
            Some(module) => {
                ctx.reply(format!("Exited module '{}'", module.name));
            }
            None => ctx.reply("No active module session"),
        },
        Some("paste") => {
            let module = if let Some(name) = rest.first() {
                ctx.service.modules.load(name)?
            } else if let Some(session) = ctx.service.studio.session(ctx.player) {
                Arc::new(session.module)
            } else {
                return Err(WorldEditError::NotFound(
                    "no active module session".to_owned(),
                ));
            };
            let position = ctx
                .service
                .positions
                .get(ctx.player)
                .copied()
                .ok_or_else(|| {
                    WorldEditError::Usage(
                        "player position unknown; set it before /module paste".to_owned(),
                    )
                })?;
            let count = inject_module_into_chunk(ctx.world, &module, position)?;
            ctx.reply(format!(
                "Pasted {count} blocks from module '{}'",
                module.name
            ));
        }
        Some("list") => {
            let modules = ctx.service.modules.list()?;
            if modules.is_empty() {
                ctx.reply("No modules");
            } else {
                ctx.reply(format!("Modules: {}", modules.join(", ")));
            }
        }
        Some("delete") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("/module delete <name>".to_owned()))?;
            if ctx.service.modules.delete(name)? {
                ctx.reply(format!("Deleted module '{name}'"));
            } else {
                return Err(WorldEditError::NotFound(name.clone()));
            }
        }
        _ => {
            return Err(WorldEditError::Usage(
                "/module <new|edit|save|exit|paste|list|delete>".to_owned(),
            ));
        }
    }
    Ok(())
}

fn complete_module(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, MODULE_SUBCOMMANDS, ctx.current);
        if matches!(ctx.current, "edit" | "paste" | "delete") {
            ctx.push_modules(&mut out, "");
        }
    } else if ctx.arg_index == 1 {
        let sub = ctx.tokens[1].to_ascii_lowercase();
        if matches!(sub.as_str(), "edit" | "paste" | "delete") {
            ctx.push_modules(&mut out, ctx.current);
        }
    }
    finish(out)
}
