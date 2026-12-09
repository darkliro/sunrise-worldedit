//! Chunk commands: inspect, list and delete the chunks of a selection.

use crate::error::{Result, WorldEditError};
use crate::world::{chunk_of, chunks_of};

use super::args::parse_i32;
use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "/chunkinfo",
        &[],
        &["/chunkinfo"],
        "sunrise.worldedit.chunk.info",
        chunkinfo,
    ),
    CommandSpec::new(
        "/listchunks",
        &[],
        &["/listchunks [-p <page>]"],
        "sunrise.worldedit.chunk.list",
        listchunks,
    )
    .with_completion(|ctx| complete_flags(ctx, &["-p"])),
    CommandSpec::new(
        "/delchunks",
        &[],
        &["/delchunks"],
        "sunrise.worldedit.chunk.delete",
        delchunks,
    ),
];

const PAGE_SIZE: usize = 20;

fn chunkinfo(ctx: &mut CommandContext<'_>) -> Result<()> {
    let pos = ctx.service.position(ctx.player).ok_or_else(|| {
        WorldEditError::Usage(
            "/chunkinfo needs a known player position; set the player pose first".to_owned(),
        )
    })?;
    let chunk = chunk_of(pos);
    let loaded = ctx.world.is_chunk_loaded(chunk);
    let selection_chunks = ctx
        .service
        .sessions
        .selection(ctx.player)
        .filter(|selection| selection.world_id == ctx.world.world_id())
        .map_or(0, |selection| chunks_of(selection).len());
    ctx.reply(format!(
        "Chunk ({}, {}) at ({}, {}, {}): {}, selection spans {selection_chunks} chunk(s)",
        chunk.0,
        chunk.1,
        pos.x,
        pos.y,
        pos.z,
        if loaded { "loaded" } else { "not loaded" }
    ));
    Ok(())
}

fn listchunks(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/listchunks [-p <page>]";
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
                    "unknown /listchunks argument '{other}'; usage: {usage}"
                )));
            }
        }
        index += 1;
    }
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    let chunks = chunks_of(&selection);
    let pages = chunks.len().div_ceil(PAGE_SIZE);
    if page > pages {
        return Err(WorldEditError::Usage(format!(
            "page {page} is outside 1..={pages}"
        )));
    }
    let start = (page - 1) * PAGE_SIZE;
    let shown: Vec<String> = chunks
        .iter()
        .skip(start)
        .take(PAGE_SIZE)
        .map(|&(x, z)| {
            let state = if ctx.world.is_chunk_loaded((x, z)) {
                "loaded"
            } else {
                "not loaded"
            };
            format!("({x}, {z}) {state}")
        })
        .collect();
    ctx.reply(format!(
        "Chunks (page {page}/{pages}): {}",
        shown.join(", ")
    ));
    Ok(())
}

fn delchunks(ctx: &mut CommandContext<'_>) -> Result<()> {
    if !ctx.args.is_empty() {
        return Err(WorldEditError::Usage(
            "/delchunks (selection only; chunk timestamps are unavailable)".to_owned(),
        ));
    }
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let chunks = chunks_of(&selection);
    let mut removed = 0usize;
    let mut deleted = 0usize;
    for chunk in chunks {
        let count = ctx.world.delete_chunk(chunk)?;
        removed += count;
        deleted += 1;
    }
    ctx.reply(format!(
        "Deleted {deleted} chunk(s), {removed} block(s) removed"
    ));
    Ok(())
}

fn complete_flags(ctx: &CompletionContext<'_>, flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.current.starts_with('-') {
        push_prefix(&mut out, flags, ctx.current);
    }
    finish(out)
}
