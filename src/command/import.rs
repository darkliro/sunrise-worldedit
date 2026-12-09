//! Import commands: mounting solo worlds and clipping them into modules.

use crate::anvil_import::{SoloWorld, clip_chunk, clip_selection};
use crate::error::{Result, WorldEditError};

use super::completion::{IMPORT_SUBCOMMANDS, finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "/import",
    &["import"],
    &["/import <mount|unmount|clip>"],
    "sunrise.worldedit.import",
    import,
)
.with_completion(complete_import)];

fn import(ctx: &mut CommandContext<'_>) -> Result<()> {
    let subcommand = ctx.args.first().map(|arg| arg.to_ascii_lowercase());
    let rest = ctx.args.get(1..).unwrap_or(&[]);
    match subcommand.as_deref() {
        Some("mount") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("/import mount <name> <path>".to_owned()))?;
            let path = rest
                .get(1)
                .ok_or_else(|| WorldEditError::Usage("/import mount <name> <path>".to_owned()))?;
            let mount = SoloWorld::mount(name.clone(), path)?;
            ctx.service.mounts.insert(name.clone(), mount);
            ctx.reply(format!("Mounted '{name}' from {path}"));
        }
        Some("unmount") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("/import unmount <name>".to_owned()))?;
            if ctx.service.mounts.remove(name).is_some() {
                ctx.reply(format!("Unmounted '{name}'"));
            } else {
                return Err(WorldEditError::NotFound(name.clone()));
            }
        }
        Some("clip") => {
            let mut edit = false;
            let mut positional = Vec::new();
            for arg in rest {
                if arg == "--edit" {
                    edit = true;
                } else {
                    positional.push(arg.as_str());
                }
            }
            let (mount_name, module_name) = match positional.as_slice() {
                [module_name] => {
                    if ctx.service.mounts.len() == 1 {
                        let name = ctx.service.mounts.keys().next().expect("one mount").clone();
                        (name, (*module_name).to_owned())
                    } else {
                        return Err(WorldEditError::Usage(
                            "/import clip <mount> <module> [--edit]".to_owned(),
                        ));
                    }
                }
                [mount_name, module_name, ..] => {
                    ((*mount_name).to_owned(), (*module_name).to_owned())
                }
                [] => {
                    return Err(WorldEditError::Usage(
                        "/import clip <mount> <module> [--edit]".to_owned(),
                    ));
                }
            };

            let clipper = ctx
                .service
                .clippers
                .get(ctx.player)
                .cloned()
                .ok_or(WorldEditError::NoSelection)?;
            let mount = ctx
                .service
                .mounts
                .get(&mount_name)
                .ok_or_else(|| WorldEditError::NotFound(mount_name.clone()))?;
            let module = if let Some(chunk) = clipper.chunk {
                clip_chunk(mount, chunk, &module_name, false)?
            } else {
                let selection = clipper.selection(mount.name.clone())?;
                clip_selection(mount, &selection, &module_name, false)?
            };
            let module = ctx.service.modules.insert(module);
            ctx.service.modules.save(&module)?;
            if edit {
                ctx.service.studio.edit(ctx.player, &module)?;
            }
            ctx.reply(format!(
                "Imported module '{}' ({} blocks)",
                module.name,
                module.cell_count()
            ));
        }
        _ => {
            return Err(WorldEditError::Usage(
                "/import <mount|unmount|clip>".to_owned(),
            ));
        }
    }
    Ok(())
}

fn complete_import(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, IMPORT_SUBCOMMANDS, ctx.current);
        if matches!(ctx.current, "unmount" | "clip") {
            ctx.push_mounts(&mut out, "");
        }
    } else if ctx.arg_index == 1 {
        let sub = ctx.tokens[1].to_ascii_lowercase();
        if matches!(sub.as_str(), "unmount" | "clip") {
            ctx.push_mounts(&mut out, ctx.current);
        }
    }
    finish(out)
}
