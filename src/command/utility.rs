//! Utility commands: terrain holes, fluids, near-player edits and calculation.

use std::collections::HashMap;

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::model::expression::eval_str;
use crate::pattern::{mask_matches, parse_block_state, parse_mask, parse_pattern};
use crate::types::{CuboidSelection, StoredBlock};
use crate::world::{ChunkReadiness, chunks_of};

use super::args::{air_pattern, parse_i32};
use super::context::CommandContext;
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//fill",
        &["/fill"],
        &["//fill <pattern> <radius> [depth]"],
        "sunrise.worldedit.fill",
        fill,
    ),
    CommandSpec::new(
        "//fillr",
        &["/fillr"],
        &["//fillr <pattern> <radius> [depth]"],
        "sunrise.worldedit.fill.recursive",
        fillr,
    ),
    CommandSpec::new(
        "//drain",
        &["/drain"],
        &["//drain [-w] <radius>"],
        "sunrise.worldedit.drain",
        drain,
    ),
    CommandSpec::new(
        "/fixwater",
        &["//fixwater"],
        &["/fixwater <radius>"],
        "sunrise.worldedit.fixwater",
        fixwater,
    ),
    CommandSpec::new(
        "/fixlava",
        &["//fixlava"],
        &["/fixlava <radius>"],
        "sunrise.worldedit.fixlava",
        fixlava,
    ),
    CommandSpec::new(
        "/removeabove",
        &["//removeabove"],
        &["/removeabove [size] [height]"],
        "sunrise.worldedit.removeabove",
        removeabove,
    ),
    CommandSpec::new(
        "/removebelow",
        &["//removebelow"],
        &["/removebelow [size] [height]"],
        "sunrise.worldedit.removebelow",
        removebelow,
    ),
    CommandSpec::new(
        "/removenear",
        &["//removenear"],
        &["/removenear <mask> [radius]"],
        "sunrise.worldedit.removenear",
        removenear,
    ),
    CommandSpec::new(
        "/replacenear",
        &["//replacenear"],
        &["/replacenear <radius> [from] <to>"],
        "sunrise.worldedit.replacenear",
        replacenear,
    ),
    CommandSpec::new(
        "/green",
        &["//green"],
        &["/green [-f] [size] [height]"],
        "sunrise.worldedit.green",
        green,
    ),
    CommandSpec::new(
        "/snow",
        &["//snow"],
        &["/snow [-s] [size] [height]"],
        "sunrise.worldedit.snow",
        snow,
    ),
    CommandSpec::new(
        "/thaw",
        &["//thaw"],
        &["/thaw [size] [height]"],
        "sunrise.worldedit.thaw",
        thaw,
    ),
    CommandSpec::new(
        "/extinguish",
        &["//extinguish", "//ex", "/ex", "//ext", "/ext"],
        &["/extinguish [radius]"],
        "sunrise.worldedit.extinguish",
        extinguish,
    ),
    CommandSpec::new(
        "//calculate",
        &["//calc", "//eval", "//evaluate", "//solve"],
        &["//calculate <input...>"],
        "sunrise.worldedit.calc",
        calculate,
    ),
];

fn placement(ctx: &CommandContext<'_>, usage: &str) -> Result<IVec3> {
    ctx.service.position(ctx.player).ok_or_else(|| {
        WorldEditError::Usage(format!(
            "{usage} needs a known player position; set the player pose first"
        ))
    })
}

fn box_selection(ctx: &CommandContext<'_>, min: IVec3, max: IVec3) -> CuboidSelection {
    CuboidSelection::new(ctx.world.world_id().to_owned(), min, max)
}

fn parse_radius(raw: Option<&str>, usage: &str, default: i32) -> Result<i32> {
    let value = match raw {
        Some(raw) => parse_i32(raw, usage)?,
        None => default,
    };
    if value < 0 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok(value)
}

fn is_air(before: Option<&StoredBlock>) -> bool {
    before
        .and_then(|before| parse_block_state(&before.state).ok())
        .is_none_or(|state| state.is_air())
}

fn fill(ctx: &mut CommandContext<'_>) -> Result<()> {
    fill_impl(ctx, "//fill <pattern> <radius> [depth]", "fill")
}

fn fillr(ctx: &mut CommandContext<'_>) -> Result<()> {
    fill_impl(ctx, "//fillr <pattern> <radius> [depth]", "fillr")
}

fn fill_impl(ctx: &mut CommandContext<'_>, usage: &str, label: &str) -> Result<()> {
    if ctx.args.len() < 2 || ctx.args.len() > 3 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let pattern = parse_pattern(&ctx.args[0])?;
    let radius = parse_radius(ctx.args.get(1).map(String::as_str), usage, 0)?;
    let depth = parse_radius(ctx.args.get(2).map(String::as_str), usage, 1)?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        IVec3::new(center.x - radius, center.y - depth + 1, center.z - radius),
        IVec3::new(center.x + radius, center.y, center.z + radius),
    );
    ctx.check_volume(&selection)?;
    let job =
        ctx.service
            .engine
            .fill_where(ctx.world, &selection, &pattern, label, |_, before| {
                Ok(is_air(before))
            })?;
    ctx.queue_or_run(job, true)
}

fn drain(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//drain [-w] <radius>";
    let mut waterlog = false;
    let mut positional = Vec::new();
    for arg in ctx.args {
        match arg.as_str() {
            "-w" => waterlog = true,
            other if other.starts_with('-') => {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            other => positional.push(other),
        }
    }
    if positional.len() != 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let radius = parse_radius(positional.first().copied(), usage, 0)?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        center - IVec3::splat(radius),
        center + IVec3::splat(radius),
    );
    ctx.check_volume(&selection)?;
    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "drain", move |_, before| {
                let before = before?;
                let Ok(parsed) = parse_block_state(&before.state) else {
                    return None;
                };
                if is_water(&parsed.name) {
                    return Some(StoredBlock {
                        state: "minecraft:air".to_owned(),
                        nbt: None,
                    });
                }
                if waterlog
                    && parsed
                        .properties
                        .get("waterlogged")
                        .is_some_and(|value| value == "true")
                {
                    let mut state = parsed.clone();
                    state
                        .properties
                        .insert("waterlogged".to_owned(), "false".to_owned());
                    return Some(StoredBlock {
                        state: state.canonical(),
                        nbt: None,
                    });
                }
                None
            })?;
    ctx.queue_or_run(job, true)
}

fn is_water(name: &str) -> bool {
    matches!(name, "water" | "minecraft:water")
}

fn is_lava(name: &str) -> bool {
    matches!(name, "lava" | "minecraft:lava")
}

fn fixfluid(ctx: &mut CommandContext<'_>, usage: &str, want_lava: bool) -> Result<()> {
    if ctx.args.len() != 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let radius = parse_radius(ctx.args.first().map(String::as_str), usage, 0)?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        center - IVec3::splat(radius),
        center + IVec3::splat(radius),
    );
    ctx.check_volume(&selection)?;
    let target = if want_lava {
        "minecraft:lava[level=0]"
    } else {
        "minecraft:water[level=0]"
    };
    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "fixfluid", move |_, before| {
                let before = before?;
                let Ok(parsed) = parse_block_state(&before.state) else {
                    return None;
                };
                let matches = if want_lava {
                    is_lava(&parsed.name)
                } else {
                    is_water(&parsed.name)
                };
                matches.then(|| StoredBlock {
                    state: target.to_owned(),
                    nbt: None,
                })
            })?;
    ctx.queue_or_run(job, true)
}

fn fixwater(ctx: &mut CommandContext<'_>) -> Result<()> {
    fixfluid(ctx, "/fixwater <radius>", false)
}

fn fixlava(ctx: &mut CommandContext<'_>) -> Result<()> {
    fixfluid(ctx, "/fixlava <radius>", true)
}

fn removeabove(ctx: &mut CommandContext<'_>) -> Result<()> {
    remove_vertical(ctx, true)
}

fn removebelow(ctx: &mut CommandContext<'_>) -> Result<()> {
    remove_vertical(ctx, false)
}

fn remove_vertical(ctx: &mut CommandContext<'_>, above: bool) -> Result<()> {
    let usage = if above {
        "/removeabove [size] [height]"
    } else {
        "/removebelow [size] [height]"
    };
    if ctx.args.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let size = parse_radius(ctx.args.first().map(String::as_str), usage, 0)?;
    let height = parse_radius(ctx.args.get(1).map(String::as_str), usage, 100)?;
    let center = placement(ctx, usage)?;
    let (min, max) = if above {
        (
            IVec3::new(center.x - size, center.y + 1, center.z - size),
            IVec3::new(center.x + size, center.y + height, center.z + size),
        )
    } else {
        (
            IVec3::new(center.x - size, center.y - height, center.z - size),
            IVec3::new(center.x + size, center.y - 1, center.z + size),
        )
    };
    let selection = box_selection(ctx, min, max);
    ctx.check_volume(&selection)?;
    let job = ctx
        .service
        .engine
        .rewrite_where(ctx.world, &selection, "remove", |_, before| {
            if is_air(before) {
                None
            } else {
                Some(StoredBlock {
                    state: "minecraft:air".to_owned(),
                    nbt: None,
                })
            }
        })?;
    ctx.queue_or_run(job, true)
}

fn removenear(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/removenear <mask> [radius]";
    if ctx.args.is_empty() || ctx.args.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let mask = parse_mask(&ctx.args[0])?;
    let radius = parse_radius(ctx.args.get(1).map(String::as_str), usage, 5)?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        center - IVec3::splat(radius),
        center + IVec3::splat(radius),
    );
    ctx.check_volume(&selection)?;
    let job = ctx.service.engine.rewrite_where(
        ctx.world,
        &selection,
        "removenear",
        move |_, before| {
            let before = before?;
            let Ok(parsed) = parse_block_state(&before.state) else {
                return None;
            };
            mask_matches(&mask, &parsed).then(|| StoredBlock {
                state: "minecraft:air".to_owned(),
                nbt: None,
            })
        },
    )?;
    ctx.queue_or_run(job, true)
}

fn replacenear(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/replacenear <radius> [from] <to>";
    if ctx.args.len() < 2 || ctx.args.len() > 3 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let radius = parse_radius(ctx.args.first().map(String::as_str), usage, 0)?;
    let (mask, pattern) = if ctx.args.len() == 2 {
        (None, &ctx.args[1])
    } else {
        (Some(parse_mask(&ctx.args[1])?), &ctx.args[2])
    };
    let pattern = parse_pattern(pattern)?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        center - IVec3::splat(radius),
        center + IVec3::splat(radius),
    );
    ctx.check_volume(&selection)?;
    let job = ctx.service.engine.replace(
        ctx.world,
        &selection,
        mask.as_ref(),
        &pattern,
        "replacenear",
    )?;
    ctx.queue_or_run(job, true)
}

fn green(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/green [-f] [size] [height]";
    let mut force = false;
    let mut positional = Vec::new();
    for arg in ctx.args {
        match arg.as_str() {
            "-f" => force = true,
            other if other.starts_with('-') => {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            other => positional.push(other),
        }
    }
    if positional.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let size = parse_radius(positional.first().copied(), usage, 5)?;
    let height = parse_radius(positional.get(1).copied(), usage, 5)?;
    let mask = if force {
        "minecraft:dirt,minecraft:coarse_dirt"
    } else {
        "minecraft:dirt"
    };
    let mask = parse_mask(mask)?;
    let pattern = parse_pattern("minecraft:grass_block")?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        IVec3::new(center.x - size, center.y - height, center.z - size),
        IVec3::new(center.x + size, center.y + height, center.z + size),
    );
    ctx.check_volume(&selection)?;
    let job = ctx
        .service
        .engine
        .replace(ctx.world, &selection, Some(&mask), &pattern, "green")?;
    ctx.queue_or_run(job, true)
}

fn snow(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/snow [-s] [size] [height]";
    let mut stack = false;
    let mut positional = Vec::new();
    for arg in ctx.args {
        match arg.as_str() {
            "-s" => stack = true,
            other if other.starts_with('-') => {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            other => positional.push(other),
        }
    }
    if positional.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let size = parse_radius(positional.first().copied(), usage, 5)?;
    let height = parse_radius(positional.get(1).copied(), usage, 5)?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        IVec3::new(center.x - size, center.y - height, center.z - size),
        IVec3::new(center.x + size, center.y + height, center.z + size),
    );
    ctx.check_volume(&selection)?;
    ensure_loaded(ctx, &selection)?;

    let mut targets: HashMap<IVec3, String> = HashMap::new();
    for z in (center.z - size)..=(center.z + size) {
        for x in (center.x - size)..=(center.x + size) {
            let mut top = None;
            for y in ((center.y - height)..=(center.y + height)).rev() {
                let pos = IVec3::new(x, y, z);
                let Some(state) = ctx.world.block_state(pos) else {
                    continue;
                };
                let Ok(parsed) = parse_block_state(&state) else {
                    continue;
                };
                if parsed.is_air() {
                    continue;
                }
                top = Some((pos, parsed));
                break;
            }
            let Some((pos, parsed)) = top else {
                continue;
            };
            let target = pos + IVec3::Y;
            if !stack {
                if ctx.world.block_state(target).is_none_or(|state| {
                    parse_block_state(&state)
                        .map(|parsed| parsed.is_air())
                        .unwrap_or(false)
                }) {
                    targets.insert(target, "minecraft:snow[layers=1]".to_owned());
                }
                continue;
            }
            if parsed.name == "minecraft:snow" || parsed.name == "snow" {
                let layers = parsed
                    .properties
                    .get("layers")
                    .and_then(|value| value.parse::<u8>().ok())
                    .unwrap_or(1);
                if layers < 8 {
                    let mut next = parsed.clone();
                    next.properties
                        .insert("layers".to_owned(), (layers + 1).to_string());
                    targets.insert(pos, next.canonical());
                }
            } else {
                targets.insert(target, "minecraft:snow[layers=1]".to_owned());
            }
        }
    }

    let job = ctx
        .service
        .engine
        .rewrite_where(ctx.world, &selection, "snow", move |pos, _| {
            targets.get(&pos).map(|state| StoredBlock {
                state: state.clone(),
                nbt: None,
            })
        })?;
    ctx.queue_or_run(job, true)
}

fn thaw(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/thaw [size] [height]";
    if ctx.args.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let size = parse_radius(ctx.args.first().map(String::as_str), usage, 5)?;
    let height = parse_radius(ctx.args.get(1).map(String::as_str), usage, 5)?;
    let mask = parse_mask(
        "minecraft:snow,minecraft:snow_block,minecraft:ice,minecraft:packed_ice,minecraft:blue_ice",
    )?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        IVec3::new(center.x - size, center.y - height, center.z - size),
        IVec3::new(center.x + size, center.y + height, center.z + size),
    );
    ctx.check_volume(&selection)?;
    let air = air_pattern();
    let job = ctx
        .service
        .engine
        .replace(ctx.world, &selection, Some(&mask), &air, "thaw")?;
    ctx.queue_or_run(job, true)
}

fn extinguish(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/extinguish [radius]";
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let radius = parse_radius(ctx.args.first().map(String::as_str), usage, 5)?;
    let mask = parse_mask("minecraft:fire,minecraft:soul_fire")?;
    let center = placement(ctx, usage)?;
    let selection = box_selection(
        ctx,
        center - IVec3::splat(radius),
        center + IVec3::splat(radius),
    );
    ctx.check_volume(&selection)?;
    let air = air_pattern();
    let job = ctx
        .service
        .engine
        .replace(ctx.world, &selection, Some(&mask), &air, "extinguish")?;
    ctx.queue_or_run(job, true)
}

fn ensure_loaded(ctx: &mut CommandContext<'_>, selection: &CuboidSelection) -> Result<()> {
    match ctx.world.ensure_chunks(&chunks_of(selection)) {
        ChunkReadiness::Ready => Ok(()),
        ChunkReadiness::Pending(missing) => Err(WorldEditError::ChunkPending(missing)),
        ChunkReadiness::Failed(failed) => Err(WorldEditError::ChunkUnavailable(failed)),
    }
}

fn calculate(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.is_empty() {
        return Err(WorldEditError::Usage("//calculate <input...>".to_owned()));
    }
    let source = ctx.args.join(" ");
    let value = eval_str(&source).map_err(|error| WorldEditError::Parse(error.to_string()))?;
    ctx.reply(value.to_string());
    Ok(())
}
