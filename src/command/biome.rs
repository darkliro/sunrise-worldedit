//! Biome commands: inspect, list, set and replace biomes.

use std::collections::BTreeSet;

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::model::biome::BiomeChange;
use crate::types::{BiomeId, HistoryEntry};

use super::args::parse_i32;
use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "/biomeinfo",
        &[],
        &["/biomeinfo [-t] [-p <x> <z>]"],
        "sunrise.worldedit.biome.info",
        biomeinfo,
    )
    .with_completion(|ctx| complete_flags(ctx, &["-t", "-p"])),
    CommandSpec::new(
        "/biomelist",
        &["/biomels"],
        &["/biomelist [-p <page>]"],
        "sunrise.worldedit.biome.list",
        biomelist,
    )
    .with_completion(|ctx| complete_flags(ctx, &["-p"])),
    CommandSpec::new(
        "//setbiome",
        &[],
        &["//setbiome <biome> [-p]"],
        "sunrise.worldedit.biome.set",
        setbiome,
    )
    .with_completion(|ctx| complete_flags(ctx, &["-p"])),
    CommandSpec::new(
        "//replacebiome",
        &[],
        &["//replacebiome <from> <to> [-p]"],
        "sunrise.worldedit.biome.replace",
        replacebiome,
    )
    .with_completion(|ctx| complete_flags(ctx, &["-p"])),
];

const PAGE_SIZE: usize = 20;

fn biomeinfo(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/biomeinfo [-t] [-p <x> <z>]";
    let mut at_position = true;
    let mut coordinates = Vec::new();
    let mut index = 0;
    while index < ctx.args.len() {
        match ctx.args[index].as_str() {
            "-t" => at_position = true,
            "-p" => {
                at_position = false;
                index += 1;
                while index < ctx.args.len() && coordinates.len() < 3 {
                    coordinates.push(parse_i32(&ctx.args[index], usage)?);
                    index += 1;
                }
                index -= 1;
            }
            other => {
                return Err(WorldEditError::Usage(format!(
                    "unknown /biomeinfo argument '{other}'; usage: {usage}"
                )));
            }
        }
        index += 1;
    }
    let pos = if at_position {
        player_position(ctx, usage)?
    } else {
        match coordinates.as_slice() {
            [x, z] => IVec3::new(*x, player_position(ctx, usage)?.y, *z),
            [x, y, z] => IVec3::new(*x, *y, *z),
            _ => return Err(WorldEditError::Usage(usage.to_owned())),
        }
    };
    let biome = ctx
        .world
        .biome_at(pos)
        .ok_or_else(|| WorldEditError::NotFound(format!("biome at {pos}")))?;
    ctx.reply(format!(
        "Biome at ({}, {}, {}): {}",
        pos.x,
        pos.y,
        pos.z,
        biome.as_str()
    ));
    Ok(())
}

fn biomelist(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/biomelist [-p <page>]";
    let mut page = 1usize;
    let mut index = 0;
    while index < ctx.args.len() {
        match ctx.args[index].as_str() {
            "-p" => {
                index += 1;
                let raw = ctx
                    .args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                let value = parse_i32(raw, usage)?;
                if value < 1 {
                    return Err(WorldEditError::Usage(usage.to_owned()));
                }
                page = value as usize;
            }
            other => {
                return Err(WorldEditError::Usage(format!(
                    "unknown /biomelist argument '{other}'; usage: {usage}"
                )));
            }
        }
        index += 1;
    }
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let mut biomes = BTreeSet::new();
    for pos in selection.iter() {
        if let Some(biome) = ctx.world.biome_at(pos) {
            biomes.insert(biome.0);
        }
    }
    if biomes.is_empty() {
        return Err(WorldEditError::NotFound(
            "no biomes in the selection".to_owned(),
        ));
    }
    let biomes: Vec<String> = biomes.into_iter().collect();
    let pages = biomes.len().div_ceil(PAGE_SIZE);
    if page > pages {
        return Err(WorldEditError::Usage(format!(
            "page {page} is outside 1..={pages}"
        )));
    }
    let start = (page - 1) * PAGE_SIZE;
    let shown: Vec<&str> = biomes
        .iter()
        .skip(start)
        .take(PAGE_SIZE)
        .map(String::as_str)
        .collect();
    ctx.reply(format!(
        "Biomes (page {page}/{pages}): {}",
        shown.join(", ")
    ));
    Ok(())
}

fn setbiome(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//setbiome <biome> [-p]";
    let (target, at_position) = parse_biome_args(ctx.args, usage, 1)?;
    let target = BiomeId::new(target);
    if at_position {
        let pos = player_position(ctx, usage)?;
        let changes = write_biomes(ctx, &[pos], |_| true, &target)?;
        reply_change(ctx, "biome", changes);
        return Ok(());
    }
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let changes = write_biomes(
        ctx,
        &selection.iter().collect::<Vec<_>>(),
        |_| true,
        &target,
    )?;
    reply_change(ctx, "biome", changes);
    Ok(())
}

fn replacebiome(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//replacebiome <from> <to> [-p]";
    let (target, at_position, from) = {
        let (rest, at_position) = strip_position_flag(ctx.args)?;
        if rest.len() != 2 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        (rest[1].clone(), at_position, BiomeId::new(rest[0].as_str()))
    };
    let target = BiomeId::new(target);
    if at_position {
        let pos = player_position(ctx, usage)?;
        let changes = write_biomes(
            ctx,
            &[pos],
            |before| before.is_some_and(|biome| biome == from.as_str()),
            &target,
        )?;
        reply_change(ctx, "biome", changes);
        return Ok(());
    }
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let changes = write_biomes(
        ctx,
        &selection.iter().collect::<Vec<_>>(),
        |before| before.is_some_and(|biome| biome == from.as_str()),
        &target,
    )?;
    reply_change(ctx, "biome", changes);
    Ok(())
}

fn parse_biome_args(args: &[String], usage: &str, wanted: usize) -> Result<(String, bool)> {
    let (rest, at_position) = strip_position_flag(args)?;
    if rest.len() != wanted {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok((rest[0].clone(), at_position))
}

fn strip_position_flag(args: &[String]) -> Result<(Vec<String>, bool)> {
    let mut position = false;
    let mut rest = Vec::new();
    for arg in args {
        if arg == "-p" {
            position = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(
                "unknown biome flag; expected -p".to_owned(),
            ));
        } else {
            rest.push(arg.clone());
        }
    }
    Ok((rest, position))
}

fn player_position(ctx: &CommandContext<'_>, usage: &str) -> Result<IVec3> {
    ctx.service.position(ctx.player).ok_or_else(|| {
        WorldEditError::Usage(format!(
            "{usage} needs a known player position; set the player pose first"
        ))
    })
}

fn write_biomes(
    ctx: &mut CommandContext<'_>,
    positions: &[IVec3],
    matches: impl Fn(Option<&str>) -> bool,
    target: &BiomeId,
) -> Result<Vec<BiomeChange>> {
    let caps = ctx.world.capabilities();
    caps.require("biomes", caps.biomes)?;
    let world_id = ctx.world.world_id().to_owned();
    let mut changes = Vec::new();
    for &pos in positions {
        let before = ctx.world.biome_at(pos);
        if !matches(before.as_ref().map(BiomeId::as_str)) {
            continue;
        }
        if ctx.world.set_biome(pos, target)? {
            changes.push(BiomeChange {
                pos,
                before,
                after: target.clone(),
            });
        }
    }
    if !changes.is_empty() {
        ctx.service
            .sessions
            .history_mut(ctx.player)
            .record(HistoryEntry {
                label: "biome".to_owned(),
                world_id,
                changes: Vec::new(),
                entities: Vec::new(),
                biomes: changes.clone(),
            });
    }
    Ok(changes)
}

fn reply_change(ctx: &mut CommandContext<'_>, label: &str, changes: Vec<BiomeChange>) {
    ctx.reply(format!("{label}: {} cells changed", changes.len()));
}

fn complete_flags(ctx: &CompletionContext<'_>, flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.current.starts_with('-') {
        push_prefix(&mut out, flags, ctx.current);
    }
    finish(out)
}
