//! Schematic commands.

use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::modules::ModuleFormat;
use crate::schematic::{
    SchematicFormat, load_schematic as decode_schematic_auto, read_schematic_with_format,
    write_schematic,
};
use crate::storage::{atomic_write, confined_read_path, confined_write_path};
use crate::types::Clipboard;

use super::completion::{SCHEM_SUBCOMMANDS, finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

const LIST_PAGE_SIZE: usize = 10;

fn validate_schematic_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name == "."
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(WorldEditError::Parse(format!(
            "invalid schematic name `{name}`"
        )));
    }
    Ok(())
}

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "//schem",
    &["/schem", "/schematic", "//schematic"],
    &["//schem <save|load|list|delete|formats|share>"],
    "sunrise.worldedit.module",
    schem,
)
.with_completion(complete_schem)];

enum RequestedFormat {
    Schematic(SchematicFormat),
    Module(ModuleFormat),
}

fn parse_format_arg(raw: &str) -> Result<RequestedFormat> {
    match raw.to_ascii_lowercase().as_str() {
        "sponge" | "schem" | "v3" | "sponge.3" | "sponge-v3" => {
            Ok(RequestedFormat::Schematic(SchematicFormat::SpongeV3))
        }
        "v2" | "sponge.2" | "sponge-v2" => {
            Ok(RequestedFormat::Schematic(SchematicFormat::SpongeV2))
        }
        "v1" | "sponge.1" | "sponge-v1" => {
            Ok(RequestedFormat::Schematic(SchematicFormat::SpongeV1))
        }
        "legacy" | "mcedit" | "schematic" | "alpha" => {
            Ok(RequestedFormat::Schematic(SchematicFormat::LegacySchematic))
        }
        "swem" | "raw" => Ok(RequestedFormat::Module(ModuleFormat::Postcard)),
        "swez" | "compressed" => Ok(RequestedFormat::Module(ModuleFormat::CompressedPostcard)),
        _ => Err(WorldEditError::Usage(format!(
            "unknown schematic format '{raw}'; expected sponge/v3, v2, v1, legacy, swem, or swez"
        ))),
    }
}

fn schematic_file_mtime(ctx: &CommandContext<'_>, name: &str) -> SystemTime {
    let root = ctx.service.modules.root();
    let candidates = [
        ctx.service.modules.schematic_path(name),
        root.join(format!("{name}.schematic")),
        ctx.service.modules.module_path(name),
        root.join(format!("{name}.swez")),
    ];
    for path in candidates {
        if let Ok(meta) = fs::metadata(&path)
            && let Ok(modified) = meta.modified()
        {
            return modified;
        }
    }
    SystemTime::UNIX_EPOCH
}

fn resolve_load_path(
    ctx: &CommandContext<'_>,
    name: &str,
    format: Option<SchematicFormat>,
) -> Option<PathBuf> {
    if validate_schematic_name(name).is_err() {
        return None;
    }
    let root = ctx.service.modules.root();
    let mut candidates = Vec::new();
    if let Some(fmt) = format {
        candidates.push(root.join(format!("{name}.{}", fmt.extension())));
    }
    candidates.push(ctx.service.modules.schematic_path(name));
    candidates.push(root.join(format!("{name}.schematic")));
    candidates.push(root.join(name));
    candidates.into_iter().find(|path| path.is_file())
}

fn schem_save(ctx: &mut CommandContext<'_>, rest: &[String]) -> Result<()> {
    let usage = "//schem save [-f] <filename> [format]";
    let mut overwrite = false;
    let mut positional: Vec<&str> = Vec::new();
    for arg in rest {
        match arg.as_str() {
            "-f" => overwrite = true,
            other if other.starts_with('-') => {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            other => positional.push(other),
        }
    }
    if positional.is_empty() || positional.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let name = positional[0];
    validate_schematic_name(name)?;
    let requested = match positional.get(1) {
        Some(raw) => parse_format_arg(raw)?,
        None => RequestedFormat::Schematic(SchematicFormat::SpongeV3),
    };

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
    block.name = name.to_owned();

    let path = match requested {
        RequestedFormat::Schematic(format) => {
            let target = confined_write_path(
                ctx.service.modules.root(),
                &PathBuf::from(format!("{name}.{}", format.extension())),
            )
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
            if target.exists() && !overwrite {
                return Err(WorldEditError::Usage(format!(
                    "schematic '{name}' already exists; pass -f to overwrite"
                )));
            }
            if format == SchematicFormat::SpongeV3 {
                ctx.service
                    .modules
                    .save_schematic(&block, ctx.world.data_version())?
            } else {
                let bytes = write_schematic(&block, format, ctx.world.data_version())?;
                atomic_write(&target, &bytes)
                    .map_err(|error| WorldEditError::Io(error.to_string()))?;
                target
            }
        }
        RequestedFormat::Module(format) => {
            let ext = match format {
                ModuleFormat::Postcard => "swem",
                ModuleFormat::CompressedPostcard => "swez",
                ModuleFormat::SchematicV3 => "schem",
            };
            let target = confined_write_path(
                ctx.service.modules.root(),
                &PathBuf::from(format!("{name}.{ext}")),
            )
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
            if target.exists() && !overwrite {
                return Err(WorldEditError::Usage(format!(
                    "schematic '{name}' already exists; pass -f to overwrite"
                )));
            }
            ctx.service.modules.save_with_format(&block, format)?
        }
    };
    ctx.reply(format!("Saved schematic '{name}' to {}", path.display()));
    Ok(())
}

fn schem_load(ctx: &mut CommandContext<'_>, rest: &[String]) -> Result<()> {
    let usage = "//schem load <schematic> [format]";
    if rest.is_empty() || rest.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let name = &rest[0];
    validate_schematic_name(name)?;
    let requested = match rest.get(1) {
        Some(raw) => Some(parse_format_arg(raw)?),
        None => None,
    };

    let mut block = match requested {
        Some(RequestedFormat::Schematic(format)) => {
            let path = resolve_load_path(ctx, name, Some(format))
                .ok_or_else(|| WorldEditError::NotFound(name.clone()))?;
            let bytes = fs::read(&path).map_err(|error| WorldEditError::Io(error.to_string()))?;
            let (loaded, _) = read_schematic_with_format(&bytes, format)?;
            loaded
        }
        Some(RequestedFormat::Module(_)) => (*ctx.service.modules.load_any(name)?).clone(),
        None => match ctx.service.modules.load_schematic(name) {
            Ok(module) => (*module).clone(),
            Err(WorldEditError::NotFound(_)) => {
                let path = resolve_load_path(ctx, name, None)
                    .ok_or_else(|| WorldEditError::NotFound(name.clone()))?;
                let bytes =
                    fs::read(&path).map_err(|error| WorldEditError::Io(error.to_string()))?;
                let (loaded, _) = decode_schematic_auto(&bytes)?;
                loaded
            }
            Err(err) => return Err(err),
        },
    };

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
    Ok(())
}

fn schem_list(ctx: &mut CommandContext<'_>, rest: &[String]) -> Result<()> {
    let usage = "//schem list [-p <page>] [-d] [-n]";
    let mut page: usize = 1;
    let mut sort_oldest = false;
    let mut sort_newest = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "-p" => {
                i += 1;
                let raw = rest
                    .get(i)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                page = raw
                    .parse::<usize>()
                    .ok()
                    .filter(|&p| p >= 1)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            }
            "-d" => {
                sort_oldest = true;
                sort_newest = false;
            }
            "-n" => {
                sort_newest = true;
                sort_oldest = false;
            }
            _ => return Err(WorldEditError::Usage(usage.to_owned())),
        }
        i += 1;
    }

    let mut schematics = ctx.service.modules.list()?;
    if schematics.is_empty() {
        ctx.reply("No schematics");
        return Ok(());
    }
    if sort_oldest || sort_newest {
        let mut keyed: Vec<(String, SystemTime)> = schematics
            .into_iter()
            .map(|name| {
                let mtime = schematic_file_mtime(ctx, &name);
                (name, mtime)
            })
            .collect();
        keyed.sort_by(|a, b| {
            let ord = if sort_newest {
                b.1.cmp(&a.1)
            } else {
                a.1.cmp(&b.1)
            };
            ord.then_with(|| a.0.cmp(&b.0))
        });
        schematics = keyed.into_iter().map(|(name, _)| name).collect();
    }

    let total_pages = schematics.len().div_ceil(LIST_PAGE_SIZE);
    let clamped = page.min(total_pages);
    let start = (clamped - 1) * LIST_PAGE_SIZE;
    let end = (start + LIST_PAGE_SIZE).min(schematics.len());
    let slice = &schematics[start..end];
    if total_pages > 1 || page > 1 {
        ctx.reply(format!(
            "Schematics (page {clamped}/{total_pages}): {}",
            slice.join(", ")
        ));
    } else {
        ctx.reply(format!("Schematics: {}", slice.join(", ")));
    }
    Ok(())
}

fn schem(ctx: &mut CommandContext<'_>) -> Result<()> {
    let subcommand = ctx.args.first().map(|arg| arg.to_ascii_lowercase());
    let rest = ctx.args.get(1..).unwrap_or(&[]);
    match subcommand.as_deref() {
        Some("save") => schem_save(ctx, rest)?,
        Some("load") => schem_load(ctx, rest)?,
        Some("list") | Some("all") | Some("ls") => schem_list(ctx, rest)?,
        Some("formats") | Some("listformats") | Some("f") => {
            ctx.reply(
                "Formats: sponge v3 (.schem) save/load, sponge v1-v2 and legacy .schematic read, SWEM/SWEZ native modules"
                    .to_owned(),
            );
        }
        Some("share") => {
            let name = match rest.first() {
                Some(name) => name.clone(),
                None => ctx
                    .service
                    .sessions
                    .clipboard(ctx.player)
                    .ok_or(WorldEditError::NoClipboard)?
                    .block
                    .name
                    .clone(),
            };
            if name.trim().is_empty() || name == "clipboard" {
                return Err(WorldEditError::Usage(
                    "//schem share <name> (or save the clipboard under a name first)".to_owned(),
                ));
            }
            validate_schematic_name(&name)?;
            let source = confined_read_path(
                ctx.service.modules.root(),
                &PathBuf::from(format!("{name}.schem")),
            )
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
            if !source.is_file() {
                return Err(WorldEditError::NotFound(format!(
                    "schematic '{name}' (save it before sharing)"
                )));
            }
            let target = confined_write_path(
                ctx.service.modules.root(),
                &PathBuf::from("share").join(format!("{name}.schem")),
            )
            .map_err(|error| WorldEditError::Io(error.to_string()))?;
            let bytes = fs::read(&source).map_err(|error| WorldEditError::Io(error.to_string()))?;
            atomic_write(&target, &bytes).map_err(|error| WorldEditError::Io(error.to_string()))?;
            ctx.reply(format!(
                "Shared schematic '{name}' to {} (local export; no upload service configured)",
                target.display()
            ));
        }
        Some("delete") => {
            let name = rest
                .first()
                .ok_or_else(|| WorldEditError::Usage("//schem delete <name>".to_owned()))?;
            validate_schematic_name(name)?;
            if ctx.service.modules.delete(name)? {
                ctx.reply(format!("Deleted schematic '{name}'"));
            } else {
                return Err(WorldEditError::NotFound(name.clone()));
            }
        }
        _ => {
            return Err(WorldEditError::Usage(
                "//schem <save|load|list|delete|formats|share>".to_owned(),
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
