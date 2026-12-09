//! Region commands: selection shaping and block edits over a region.

use std::collections::{HashMap, HashSet, VecDeque};

use glam::{IVec3, Vec3};

use crate::error::{Result, WorldEditError};
use crate::model::expression::{EvalContext, Expression};
use crate::pattern::{mask_matches, parse_block_state, parse_mask, parse_pattern};
use crate::types::{BiomeId, BlockMask, BlockPattern, CuboidSelection, StoredBlock};
use crate::world::{ChunkReadiness, chunks_of};

use super::args::{
    AxisDirection, ExpandTarget, contract_selection, expand_selection, parse_direction,
    parse_expand, parse_hollow_args, parse_i32, pattern_argument, require_cuboid,
};
use super::completion::{finish, push_directions, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::flags::parse_hv_amount;
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//shift",
        &["/shift"],
        &["//shift <amount> [direction]"],
        "sunrise.worldedit.shift",
        shift,
    )
    .with_completion(complete_shift_or_stack),
    CommandSpec::new(
        "//expand",
        &["/expand"],
        &["//expand [<amount>] [direction]"],
        "sunrise.worldedit.expand",
        expand,
    )
    .with_completion(complete_expand),
    CommandSpec::new(
        "//contract",
        &["/contract"],
        &["//contract <amount> [direction]"],
        "sunrise.worldedit.expand",
        contract,
    )
    .with_completion(complete_contract),
    CommandSpec::new(
        "//outset",
        &["/outset"],
        &["//outset [-hv] <amount>"],
        "sunrise.worldedit.outset",
        outset,
    ),
    CommandSpec::new(
        "//inset",
        &["/inset"],
        &["//inset [-hv] <amount>"],
        "sunrise.worldedit.inset",
        inset,
    ),
    CommandSpec::new(
        "//set",
        &["/set"],
        &["//set <pattern>"],
        "sunrise.worldedit.set",
        set,
    ),
    CommandSpec::new(
        "//replace",
        &["/replace"],
        &["//replace [mask] <pattern>"],
        "sunrise.worldedit.replace",
        replace,
    ),
    CommandSpec::new(
        "//walls",
        &["/walls"],
        &["//walls <pattern>"],
        "sunrise.worldedit.walls",
        walls,
    ),
    CommandSpec::new(
        "//faces",
        &["/faces"],
        &["//faces <pattern>"],
        "sunrise.worldedit.faces",
        faces,
    ),
    CommandSpec::new(
        "//outline",
        &["/outline"],
        &["//outline <pattern>"],
        "sunrise.worldedit.outline",
        outline,
    ),
    CommandSpec::new(
        "//hollow",
        &["/hollow"],
        &["//hollow [thickness] [pattern]"],
        "sunrise.worldedit.hollow",
        hollow,
    ),
    CommandSpec::new(
        "//overlay",
        &["/overlay"],
        &["//overlay <pattern>"],
        "sunrise.worldedit.overlay",
        overlay,
    ),
    CommandSpec::new(
        "//stack",
        &["/stack"],
        &["//stack [-aebrs] [-m <mask>] [count] [direction]"],
        "sunrise.worldedit.stack",
        stack,
    )
    .with_completion(complete_stack),
    CommandSpec::new(
        "//move",
        &["/move"],
        &["//move [-aebrs] [-m <mask>] [count] [direction] [leave-pattern]"],
        "sunrise.worldedit.move",
        move_selection,
    )
    .with_completion(complete_move),
    CommandSpec::new(
        "//center",
        &["/center", "//middle", "/middle"],
        &["//center <pattern>"],
        "sunrise.worldedit.region.center",
        center,
    ),
    CommandSpec::new(
        "//line",
        &["/line"],
        &["//line [-h] <pattern> [thickness]"],
        "sunrise.worldedit.region.line",
        line,
    )
    .with_completion(complete_line),
    CommandSpec::new(
        "//curve",
        &["/curve"],
        &["//curve [-h] <pattern> [thickness]"],
        "sunrise.worldedit.region.curve",
        curve,
    )
    .with_completion(complete_line),
    CommandSpec::new(
        "//deform",
        &["/deform"],
        &["//deform [-corl] <expression...>"],
        "sunrise.worldedit.region.deform",
        deform,
    )
    .with_completion(complete_deform),
    CommandSpec::new(
        "//flora",
        &["/flora"],
        &["//flora [density]"],
        "sunrise.worldedit.region.flora",
        flora,
    ),
    CommandSpec::new(
        "//forest",
        &["/forest"],
        &["//forest [type] [density]"],
        "sunrise.worldedit.region.forest",
        forest,
    )
    .with_completion(complete_forest),
    CommandSpec::new(
        "//naturalize",
        &["/naturalize"],
        &["//naturalize"],
        "sunrise.worldedit.region.naturalize",
        naturalize,
    ),
    CommandSpec::new(
        "//regen",
        &["/regen"],
        &["//regen [-bc] [seed]"],
        "sunrise.worldedit.region.regen",
        regen,
    )
    .with_completion(complete_regen),
    CommandSpec::new(
        "//smooth",
        &["/smooth"],
        &["//smooth [iterations] [mask]"],
        "sunrise.worldedit.region.smooth",
        smooth,
    ),
    CommandSpec::new(
        "//snowsmooth",
        &["/snowsmooth"],
        &["//snowsmooth [iterations] [-l <snowBlockCount>] [-m <mask>]"],
        "sunrise.worldedit.region.snowsmooth",
        snowsmooth,
    )
    .with_completion(complete_snowsmooth),
    CommandSpec::new(
        "//update",
        &["/update"],
        &["//update [sideEffectSet]"],
        "sunrise.worldedit.update",
        update,
    ),
];

fn ensure_selection_chunks(
    ctx: &mut CommandContext<'_>,
    selection: &CuboidSelection,
) -> Result<()> {
    let chunks = chunks_of(selection);
    match ctx.world.ensure_chunks(&chunks) {
        ChunkReadiness::Ready => Ok(()),
        ChunkReadiness::Pending(missing) => Err(WorldEditError::ChunkPending(missing)),
        ChunkReadiness::Failed(failed) => Err(WorldEditError::ChunkUnavailable(failed)),
    }
}

fn is_air_block(block: Option<&StoredBlock>) -> bool {
    block
        .and_then(|b| parse_block_state(&b.state).ok())
        .is_none_or(|state| state.is_air())
}

fn shift(ctx: &mut CommandContext<'_>) -> Result<()> {
    let amount = parse_i32(
        ctx.args
            .first()
            .ok_or_else(|| WorldEditError::Usage("//shift <amount> [direction]".to_owned()))?,
        "//shift <amount> [direction]",
    )?;
    let direction = match ctx.args.get(1) {
        Some(raw) => parse_direction(raw)?,
        None => ctx
            .facing_direction()
            .ok_or_else(|| WorldEditError::Usage("//shift <amount> [direction]".to_owned()))?,
    };
    let mut selection = ctx.selection_or_err()?;
    let offset = direction.vector() * amount;
    selection.pos1 += offset;
    selection.pos2 += offset;
    ctx.service.set_selection(ctx.player, selection.clone());
    let (min, max) = (selection.min(), selection.max());
    ctx.reply(format!(
        "Selection shifted to ({}, {}, {}) - ({}, {}, {}) ({} blocks)",
        min.x,
        min.y,
        min.z,
        max.x,
        max.y,
        max.z,
        selection.volume()
    ));
    Ok(())
}

fn expand(ctx: &mut CommandContext<'_>) -> Result<()> {
    expand_or_contract(ctx, true)
}

fn contract(ctx: &mut CommandContext<'_>) -> Result<()> {
    expand_or_contract(ctx, false)
}

fn expand_or_contract(ctx: &mut CommandContext<'_>, expand: bool) -> Result<()> {
    let command = if expand { "//expand" } else { "//contract" };
    let mut selection = ctx
        .service
        .sessions
        .selection(ctx.player)
        .cloned()
        .ok_or(WorldEditError::NoSelection)?;
    let target = parse_expand(ctx.args, ctx.service.default_expand, command)?;
    let target = match target {
        ExpandTarget::Amount(amount, direction) => {
            ExpandTarget::Amount(amount, direction.or_else(|| ctx.facing_direction()))
        }
        other => other,
    };
    let verb;
    match target {
        ExpandTarget::Vert => {
            if !expand {
                return Err(WorldEditError::Usage(
                    "//contract <amount> [direction]".to_owned(),
                ));
            }
            let (min, max) = (selection.min(), selection.max());
            selection.pos1 = IVec3::new(min.x, -64, min.z);
            selection.pos2 = IVec3::new(max.x, 319, max.z);
            verb = "expanded";
        }
        ExpandTarget::Amount(amount, direction) => {
            if expand {
                expand_selection(&mut selection, amount, direction);
                verb = "expanded";
            } else {
                contract_selection(&mut selection, amount, direction);
                verb = "contracted";
            }
        }
    }
    ctx.service.set_selection(ctx.player, selection.clone());
    let (min, max) = (selection.min(), selection.max());
    ctx.reply(format!(
        "Selection {verb} to ({}, {}, {}) - ({}, {}, {}) ({} blocks)",
        min.x,
        min.y,
        min.z,
        max.x,
        max.y,
        max.z,
        selection.volume()
    ));
    Ok(())
}

fn outset(ctx: &mut CommandContext<'_>) -> Result<()> {
    outset_or_inset(ctx, true)
}

fn inset(ctx: &mut CommandContext<'_>) -> Result<()> {
    outset_or_inset(ctx, false)
}

fn outset_or_inset(ctx: &mut CommandContext<'_>, outset: bool) -> Result<()> {
    let command = if outset { "//outset" } else { "//inset" };
    let mut selection = ctx.selection_or_err()?;
    let (horizontal, vertical, amount) = parse_hv_amount(ctx.args, command)?;
    let amount = amount.max(0);
    let delta = if horizontal && !vertical {
        IVec3::new(amount, 0, amount)
    } else if vertical && !horizontal {
        IVec3::new(0, amount, 0)
    } else {
        IVec3::splat(amount)
    };
    let verb = if outset {
        selection.expand(delta);
        "outset"
    } else {
        selection.contract(delta);
        "inset"
    };
    ctx.service.set_selection(ctx.player, selection.clone());
    let (min, max) = (selection.min(), selection.max());
    ctx.reply(format!(
        "Selection {verb} to ({}, {}, {}) - ({}, {}, {}) ({} blocks)",
        min.x,
        min.y,
        min.z,
        max.x,
        max.y,
        max.z,
        selection.volume()
    ));
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SetKind {
    Set,
    Walls,
    Faces,
    Outline,
}

fn set(ctx: &mut CommandContext<'_>) -> Result<()> {
    set_like(ctx, SetKind::Set)
}

fn walls(ctx: &mut CommandContext<'_>) -> Result<()> {
    set_like(ctx, SetKind::Walls)
}

fn faces(ctx: &mut CommandContext<'_>) -> Result<()> {
    set_like(ctx, SetKind::Faces)
}

fn outline(ctx: &mut CommandContext<'_>) -> Result<()> {
    set_like(ctx, SetKind::Outline)
}

fn set_like(ctx: &mut CommandContext<'_>, kind: SetKind) -> Result<()> {
    let command = match kind {
        SetKind::Set => "//set",
        SetKind::Walls => "//walls",
        SetKind::Faces => "//faces",
        SetKind::Outline => "//outline",
    };
    let pattern = pattern_argument(ctx.args, &format!("{command} <pattern>"))?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    if kind != SetKind::Set {
        require_cuboid(&selection, command)?;
    }
    ctx.check_volume(&selection)?;
    let job = match kind {
        SetKind::Set => ctx
            .service
            .engine
            .set(ctx.world, &selection, &pattern, "set")?,
        SetKind::Walls => ctx
            .service
            .engine
            .walls(ctx.world, &selection, &pattern, "walls")?,
        SetKind::Faces => ctx
            .service
            .engine
            .outline(ctx.world, &selection, &pattern, "faces")?,
        SetKind::Outline => ctx
            .service
            .engine
            .outline(ctx.world, &selection, &pattern, "outline")?,
    };
    ctx.queue_or_run(job, true)?;
    Ok(())
}

fn replace(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.is_empty() {
        return Err(WorldEditError::Usage(
            "//replace [mask] <pattern>".to_owned(),
        ));
    }
    let (mask, pattern_arg) = if ctx.args.len() == 1 {
        (None, &ctx.args[0])
    } else {
        (Some(parse_mask(&ctx.args[0])?), &ctx.args[1])
    };
    let pattern = parse_pattern(pattern_arg)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let job =
        ctx.service
            .engine
            .replace(ctx.world, &selection, mask.as_ref(), &pattern, "replace")?;
    ctx.queue_or_run(job, true)?;
    Ok(())
}

fn hollow(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (thickness, pattern) = parse_hollow_args(ctx.args)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//hollow")?;
    ctx.check_volume(&selection)?;
    ensure_selection_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let mut solid: HashSet<IVec3> = HashSet::new();
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let pos = IVec3::new(x, y, z);
                if !is_air_block(ctx.world.stored_block(pos).as_ref()) {
                    solid.insert(pos);
                }
            }
        }
    }

    // Empty selection with explicit pattern builds a hollow shell; otherwise hollow solid interiors by Manhattan distance.
    if solid.is_empty() {
        if let Some(shell_pattern) = pattern {
            let mut shell = HashSet::new();
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    for x in min.x..=max.x {
                        let dist = (x - min.x)
                            .min(max.x - x)
                            .min(y - min.y)
                            .min(max.y - y)
                            .min(z - min.z)
                            .min(max.z - z)
                            + 1;
                        if dist <= thickness {
                            shell.insert(IVec3::new(x, y, z));
                        }
                    }
                }
            }
            let job = ctx.service.engine.fill_where(
                ctx.world,
                &selection,
                &shell_pattern,
                "hollow",
                move |pos, _| Ok(shell.contains(&pos)),
            )?;
            return ctx.queue_or_run(job, true);
        }
        return Ok(());
    }

    let neighbours = [
        IVec3::X,
        IVec3::NEG_X,
        IVec3::Y,
        IVec3::NEG_Y,
        IVec3::Z,
        IVec3::NEG_Z,
    ];
    let mut dist: HashMap<IVec3, i32> = HashMap::new();
    let mut queue: VecDeque<IVec3> = VecDeque::new();
    for &pos in &solid {
        let exposed = neighbours.iter().any(|&d| !solid.contains(&(pos + d)));
        if exposed {
            dist.insert(pos, 1);
            queue.push_back(pos);
        }
    }
    while let Some(pos) = queue.pop_front() {
        let current = dist.get(&pos).copied().unwrap_or(1);
        if current >= thickness {
            continue;
        }
        for d in neighbours {
            let next = pos + d;
            if solid.contains(&next) && !dist.contains_key(&next) {
                dist.insert(next, current + 1);
                queue.push_back(next);
            }
        }
    }

    let interior: HashSet<IVec3> = solid
        .into_iter()
        .filter(|pos| !dist.contains_key(pos))
        .collect();
    let fill_pattern = match pattern {
        Some(p) => p,
        None => parse_pattern("air")?,
    };
    let job = ctx.service.engine.fill_where(
        ctx.world,
        &selection,
        &fill_pattern,
        "hollow",
        move |pos, _| Ok(interior.contains(&pos)),
    )?;
    ctx.queue_or_run(job, true)
}

fn overlay(ctx: &mut CommandContext<'_>) -> Result<()> {
    let pattern = pattern_argument(ctx.args, "//overlay <pattern>")?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//overlay")?;
    ctx.check_volume(&selection)?;
    let job = ctx
        .service
        .engine
        .overlay(ctx.world, &selection, &pattern, "overlay")?;
    ctx.queue_or_run(job, true)?;
    Ok(())
}

struct MoveStackFlags {
    ignore_air: bool,
    entities: bool,
    biomes: bool,
    shift_selection: bool,
    raw_offset: bool,
    mask: Option<BlockMask>,
    positional: Vec<String>,
}

fn parse_move_stack_flags(args: &[String], usage: &str) -> Result<MoveStackFlags> {
    let mut ignore_air = false;
    let mut entities = false;
    let mut biomes = false;
    let mut shift_selection = false;
    let mut raw_offset = false;
    let mut mask = None;
    let mut positional = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = &args[idx];
        if arg == "-m" {
            idx += 1;
            let raw_mask = args
                .get(idx)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            mask = Some(parse_mask(raw_mask)?);
        } else if let Some(rest) = arg.strip_prefix('-')
            && !rest.is_empty()
            && !rest.chars().all(|c| c.is_ascii_digit())
        {
            for ch in rest.chars() {
                match ch {
                    'a' => ignore_air = true,
                    'e' => entities = true,
                    'b' => biomes = true,
                    's' => shift_selection = true,
                    'r' => raw_offset = true,
                    _ => return Err(WorldEditError::Usage(usage.to_owned())),
                }
            }
        } else {
            positional.push(arg.clone());
        }
        idx += 1;
    }
    Ok(MoveStackFlags {
        ignore_air,
        entities,
        biomes,
        shift_selection,
        raw_offset,
        mask,
        positional,
    })
}

fn parse_optional_direction(
    ctx: &CommandContext<'_>,
    arg: Option<&String>,
    usage: &str,
) -> Result<AxisDirection> {
    match arg {
        Some(raw) => parse_direction(raw),
        None => ctx
            .facing_direction()
            .ok_or_else(|| WorldEditError::Usage(usage.to_owned())),
    }
}

fn stack(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//stack [-aebrs] [-m <mask>] [count] [direction]";
    let parsed = parse_move_stack_flags(ctx.args, usage)?;
    if parsed.positional.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let count = match parsed.positional.first() {
        Some(raw) => parse_i32(raw, usage)?,
        None => 1,
    };
    if count < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let direction = parse_optional_direction(ctx, parsed.positional.get(1), usage)?;

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//stack")?;
    ctx.check_volume(&selection)?;

    let (min, max) = (selection.min(), selection.max());
    let size = max - min + IVec3::ONE;
    let dir_vec = direction.vector();
    let step = if parsed.raw_offset {
        dir_vec
    } else {
        IVec3::new(dir_vec.x * size.x, dir_vec.y * size.y, dir_vec.z * size.z)
    };
    let last_offset = step * count;
    let target_min = min.min(min + last_offset);
    let target_max = max.max(max + last_offset);
    let union = CuboidSelection::new(selection.world_id.clone(), target_min, target_max);
    ensure_selection_chunks(ctx, &union)?;

    let mut source_blocks: Vec<(IVec3, StoredBlock)> = Vec::new();
    let mut source_biomes: Vec<(IVec3, BiomeId)> = Vec::new();
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let pos = IVec3::new(x, y, z);
                let block = ctx.world.stored_block(pos).unwrap_or(StoredBlock {
                    state: "minecraft:air".to_owned(),
                    nbt: None,
                });
                let air = is_air_block(Some(&block));
                if parsed.ignore_air && air {
                    continue;
                }
                if let Some(mask) = parsed.mask.as_ref() {
                    let matches = parse_block_state(&block.state)
                        .ok()
                        .is_some_and(|s| mask_matches(mask, &s));
                    if !matches {
                        continue;
                    }
                }
                source_blocks.push((pos, block));
                if parsed.biomes
                    && let Some(biome) = ctx.world.biome_at(pos)
                {
                    source_biomes.push((pos, biome));
                }
            }
        }
    }

    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    for copy_idx in 1..=count {
        let delta = step * copy_idx;
        for (src, block) in &source_blocks {
            writes.insert(*src + delta, block.clone());
        }
    }

    if parsed.entities {
        let source_entities = ctx.world.entities_in(&selection)?;
        for copy_idx in 1..=count {
            let delta = step * copy_idx;
            let shift_f = Vec3::new(delta.x as f32, delta.y as f32, delta.z as f32);
            for entity in &source_entities {
                let mut cloned = entity.clone();
                cloned.id = None;
                cloned.pos += shift_f;
                let _ = ctx.world.spawn_entity(&cloned)?;
            }
        }
    }

    if parsed.biomes {
        for copy_idx in 1..=count {
            let delta = step * copy_idx;
            for (src, biome) in &source_biomes {
                let _ = ctx.world.set_biome(*src + delta, biome)?;
            }
        }
    }

    let resulting = if parsed.shift_selection {
        CuboidSelection::new(
            selection.world_id.clone(),
            min + last_offset,
            max + last_offset,
        )
    } else {
        union.clone()
    };
    ctx.service.set_selection(ctx.player, resulting);

    let job = ctx
        .service
        .engine
        .rewrite_where(ctx.world, &union, "stack", move |pos, _| {
            writes.get(&pos).cloned()
        })?;
    ctx.queue_or_run(job, true)
}

fn move_selection(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//move [-aebrs] [-m <mask>] [count] [direction] [leave-pattern]";
    let parsed = parse_move_stack_flags(ctx.args, usage)?;
    if parsed.positional.len() > 3 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let count = match parsed.positional.first() {
        Some(raw) => parse_i32(raw, usage)?,
        None => 1,
    };
    let direction = parse_optional_direction(ctx, parsed.positional.get(1), usage)?;
    let leave = match parsed.positional.get(2) {
        Some(raw) => Some(parse_pattern(raw)?),
        None => None,
    };

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//move")?;
    ctx.check_volume(&selection)?;

    let offset = direction.vector() * count;
    let (min, max) = (selection.min(), selection.max());
    let dest_min = min + offset;
    let dest_max = max + offset;
    let union = CuboidSelection::new(
        selection.world_id.clone(),
        min.min(dest_min),
        max.max(dest_max),
    );
    ensure_selection_chunks(ctx, &union)?;

    let mut moved_sources: HashSet<IVec3> = HashSet::new();
    let mut dest_writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    let mut source_biomes: Vec<(IVec3, BiomeId)> = Vec::new();
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let pos = IVec3::new(x, y, z);
                let block = ctx.world.stored_block(pos).unwrap_or(StoredBlock {
                    state: "minecraft:air".to_owned(),
                    nbt: None,
                });
                let air = is_air_block(Some(&block));
                if parsed.ignore_air && air {
                    continue;
                }
                if let Some(mask) = parsed.mask.as_ref() {
                    let matches = parse_block_state(&block.state)
                        .ok()
                        .is_some_and(|s| mask_matches(mask, &s));
                    if !matches {
                        continue;
                    }
                }
                moved_sources.insert(pos);
                dest_writes.insert(pos + offset, block);
                if parsed.biomes
                    && let Some(biome) = ctx.world.biome_at(pos)
                {
                    source_biomes.push((pos, biome));
                }
            }
        }
    }

    if parsed.entities {
        let source_entities = ctx.world.entities_in(&selection)?;
        let shift_f = Vec3::new(offset.x as f32, offset.y as f32, offset.z as f32);
        for entity in source_entities {
            if let Some(id) = entity.id {
                let _ = ctx.world.remove_entity(id)?;
            }
            let mut moved = entity;
            moved.pos += shift_f;
            let _ = ctx.world.spawn_entity(&moved)?;
        }
    }

    if parsed.biomes {
        for (src, biome) in &source_biomes {
            let _ = ctx.world.set_biome(*src + offset, biome)?;
        }
    }

    let resulting = CuboidSelection::new(selection.world_id.clone(), dest_min, dest_max);
    let _ = parsed.shift_selection;
    ctx.service.set_selection(ctx.player, resulting);

    let leave_block = match leave {
        Some(pattern) => StoredBlock {
            state: pattern
                .pick(|_| 0)
                .map(ToString::to_string)
                .unwrap_or_else(|| "minecraft:air".to_owned()),
            nbt: None,
        },
        None => StoredBlock {
            state: "minecraft:air".to_owned(),
            nbt: None,
        },
    };
    let job = ctx
        .service
        .engine
        .rewrite_where(ctx.world, &union, "move", move |pos, _| {
            if let Some(block) = dest_writes.get(&pos) {
                return Some(block.clone());
            }
            if moved_sources.contains(&pos) {
                return Some(leave_block.clone());
            }
            None
        })?;
    ctx.queue_or_run(job, true)
}

fn center(ctx: &mut CommandContext<'_>) -> Result<()> {
    let pattern = pattern_argument(ctx.args, "//center <pattern>")?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let (min, max) = (selection.min(), selection.max());
    let xs = center_axis(min.x, max.x);
    let ys = center_axis(min.y, max.y);
    let zs = center_axis(min.z, max.z);
    let filter = move |pos: IVec3, _: Option<&StoredBlock>| {
        Ok(xs.contains(&pos.x) && ys.contains(&pos.y) && zs.contains(&pos.z))
    };
    let job = ctx
        .service
        .engine
        .fill_where(ctx.world, &selection, &pattern, "center", filter)?;
    ctx.queue_or_run(job, true)
}

fn center_axis(min: i32, max: i32) -> Vec<i32> {
    let size = max - min + 1;
    if size % 2 == 1 {
        vec![min + size / 2]
    } else {
        vec![min + size / 2 - 1, min + size / 2]
    }
}

fn line(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//line [-h] <pattern> [thickness]";
    let (hollow, pattern, thickness) = parse_line_like_args(ctx.args, usage)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//line")?;
    ctx.check_volume(&selection)?;

    let (start, end) = (selection.pos1, selection.pos2);
    let delta = end - start;
    let steps = delta.x.abs().max(delta.y.abs()).max(delta.z.abs()).max(1) * 4;
    let mut spine = Vec::with_capacity((steps + 1) as usize);
    for step in 0..=steps {
        let t = step as f64 / steps as f64;
        spine.push(IVec3::new(
            (start.x as f64 + delta.x as f64 * t).round() as i32,
            (start.y as f64 + delta.y as f64 * t).round() as i32,
            (start.z as f64 + delta.z as f64 * t).round() as i32,
        ));
    }
    let targets = thicken_points(&spine, thickness, hollow);
    let job =
        ctx.service
            .engine
            .fill_where(ctx.world, &selection, &pattern, "line", move |pos, _| {
                Ok(targets.contains(&pos))
            })?;
    ctx.queue_or_run(job, true)
}

fn curve(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//curve [-h] <pattern> [thickness]";
    let (hollow, pattern, thickness) = parse_line_like_args(ctx.args, usage)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//curve")?;
    ctx.check_volume(&selection)?;

    let p0 = selection.pos1;
    let p2 = selection.pos2;
    let mid = (p0 + p2) / 2;
    let p1 = IVec3::new(mid.x, p0.y.max(p2.y), mid.z);
    let span = (p2 - p0).abs().max_element().max(1);
    let steps = span * 6;
    let mut spine = Vec::with_capacity((steps + 1) as usize);
    for step in 0..=steps {
        let t = step as f64 / steps as f64;
        let inv = 1.0 - t;
        let x = inv * inv * p0.x as f64 + 2.0 * inv * t * p1.x as f64 + t * t * p2.x as f64;
        let y = inv * inv * p0.y as f64 + 2.0 * inv * t * p1.y as f64 + t * t * p2.y as f64;
        let z = inv * inv * p0.z as f64 + 2.0 * inv * t * p1.z as f64 + t * t * p2.z as f64;
        spine.push(IVec3::new(
            x.round() as i32,
            y.round() as i32,
            z.round() as i32,
        ));
    }
    let targets = thicken_points(&spine, thickness, hollow);
    let job = ctx.service.engine.fill_where(
        ctx.world,
        &selection,
        &pattern,
        "curve",
        move |pos, _| Ok(targets.contains(&pos)),
    )?;
    ctx.queue_or_run(job, true)
}

fn parse_line_like_args(args: &[String], usage: &str) -> Result<(bool, BlockPattern, i32)> {
    let mut hollow = false;
    let mut positional = Vec::new();
    for arg in args {
        if arg == "-h" {
            hollow = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else {
            positional.push(arg.as_str());
        }
    }
    if positional.is_empty() || positional.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let pattern = parse_pattern(positional[0])?;
    let thickness = match positional.get(1) {
        Some(raw) => parse_i32(raw, usage)?,
        None => 1,
    };
    if thickness < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok((hollow, pattern, thickness))
}

fn thicken_points(spine: &[IVec3], thickness: i32, hollow: bool) -> HashSet<IVec3> {
    let radius = (thickness - 1) / 2;
    let mut targets = HashSet::new();
    for &point in spine {
        for dx in -radius..=radius {
            for dy in -radius..=radius {
                for dz in -radius..=radius {
                    if hollow
                        && thickness > 1
                        && dx.abs() < radius.max(1)
                        && dy.abs() < radius.max(1)
                        && dz.abs() < radius.max(1)
                    {
                        continue;
                    }
                    targets.insert(point + IVec3::new(dx, dy, dz));
                }
            }
        }
    }
    targets
}

fn deform(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//deform [-corl] <expression...>";
    let mut raw_coords = false;
    let mut offset_player = false;
    let mut offset_center = false;
    let mut positional = Vec::new();
    for arg in ctx.args {
        if let Some(rest) = arg.strip_prefix('-')
            && !rest.is_empty()
            && rest.chars().all(|c| matches!(c, 'c' | 'o' | 'r' | 'l'))
        {
            for ch in rest.chars() {
                match ch {
                    'r' => raw_coords = true,
                    'o' => offset_player = true,
                    'c' => offset_center = true,
                    'l' => {}
                    _ => return Err(WorldEditError::Usage(usage.to_owned())),
                }
            }
        } else {
            positional.push(arg.as_str());
        }
    }
    if positional.is_empty() {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let source = positional.join(" ");
    let expression =
        Expression::parse(&source).map_err(|error| WorldEditError::Parse(error.to_string()))?;

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_selection_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let mut snapshot: HashMap<IVec3, StoredBlock> = HashMap::new();
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = ctx.world.stored_block(pos) {
                    snapshot.insert(pos, block);
                }
            }
        }
    }

    let center_f = (
        (min.x as f64 + max.x as f64) * 0.5,
        (min.y as f64 + max.y as f64) * 0.5,
        (min.z as f64 + max.z as f64) * 0.5,
    );
    let half_f = (
        ((max.x - min.x) as f64 * 0.5).max(0.5),
        ((max.y - min.y) as f64 * 0.5).max(0.5),
        ((max.z - min.z) as f64 * 0.5).max(0.5),
    );
    let player_origin = if offset_player {
        let p = ctx
            .service
            .positions
            .get(ctx.player)
            .copied()
            .unwrap_or(min);
        (p.x as f64, p.y as f64, p.z as f64)
    } else {
        (0.0, 0.0, 0.0)
    };

    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let (in_x, in_y, in_z) = if raw_coords {
                    (x as f64, y as f64, z as f64)
                } else if offset_player {
                    (
                        x as f64 - player_origin.0,
                        y as f64 - player_origin.1,
                        z as f64 - player_origin.2,
                    )
                } else if offset_center {
                    (
                        x as f64 - center_f.0,
                        y as f64 - center_f.1,
                        z as f64 - center_f.2,
                    )
                } else {
                    (
                        (x as f64 - center_f.0) / half_f.0,
                        (y as f64 - center_f.1) / half_f.1,
                        (z as f64 - center_f.2) / half_f.2,
                    )
                };
                let mut eval_ctx = EvalContext::new();
                eval_ctx.set_xyz(in_x, in_y, in_z);
                let _ = expression
                    .eval(&mut eval_ctx)
                    .map_err(|error| WorldEditError::Parse(error.to_string()))?;
                let out_x = eval_ctx
                    .get_variable("x")
                    .and_then(|v| v.as_number().ok())
                    .unwrap_or(in_x);
                let out_y = eval_ctx
                    .get_variable("y")
                    .and_then(|v| v.as_number().ok())
                    .unwrap_or(in_y);
                let out_z = eval_ctx
                    .get_variable("z")
                    .and_then(|v| v.as_number().ok())
                    .unwrap_or(in_z);

                let src = if raw_coords {
                    IVec3::new(
                        out_x.round() as i32,
                        out_y.round() as i32,
                        out_z.round() as i32,
                    )
                } else if offset_player {
                    IVec3::new(
                        (out_x + player_origin.0).round() as i32,
                        (out_y + player_origin.1).round() as i32,
                        (out_z + player_origin.2).round() as i32,
                    )
                } else if offset_center {
                    IVec3::new(
                        (out_x + center_f.0).round() as i32,
                        (out_y + center_f.1).round() as i32,
                        (out_z + center_f.2).round() as i32,
                    )
                } else {
                    IVec3::new(
                        (out_x * half_f.0 + center_f.0).round() as i32,
                        (out_y * half_f.1 + center_f.1).round() as i32,
                        (out_z * half_f.2 + center_f.2).round() as i32,
                    )
                };
                let sampled = snapshot.get(&src).cloned().unwrap_or(StoredBlock {
                    state: "minecraft:air".to_owned(),
                    nbt: None,
                });
                writes.insert(IVec3::new(x, y, z), sampled);
            }
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "deform", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn coord_hash(x: i32, y: i32, z: i32, seed: u64) -> u64 {
    let mut h = seed
        .wrapping_add((x as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add((y as i64 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        .wrapping_add((z as i64 as u64).wrapping_mul(0x94D0_49BB_1331_11EB));
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

fn parse_density(raw: &str, usage: &str) -> Result<f64> {
    let value = raw
        .parse::<f64>()
        .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok(value)
}

fn flora(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//flora [density]";
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let density = match ctx.args.first() {
        Some(raw) => parse_density(raw, usage)?,
        None => 5.0,
    };
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_selection_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    for z in min.z..=max.z {
        for x in min.x..=max.x {
            for y in (min.y..max.y).rev() {
                let ground = IVec3::new(x, y, z);
                let above = IVec3::new(x, y + 1, z);
                if !is_air_block(ctx.world.stored_block(above).as_ref()) {
                    continue;
                }
                let Some(block) = ctx.world.stored_block(ground) else {
                    continue;
                };
                let Ok(parsed) = parse_block_state(&block.state) else {
                    continue;
                };
                if parsed.is_air() {
                    continue;
                }
                let name = parsed.name.as_str();
                let h = coord_hash(x, y, z, 0xF10A);
                let roll = (h % 10_000) as f64 / 100.0;
                if roll < density {
                    let flora_state = match name {
                        "minecraft:sand" | "minecraft:red_sand" => {
                            if (h / 10_000).is_multiple_of(3) {
                                Some("minecraft:cactus")
                            } else {
                                Some("minecraft:dead_bush")
                            }
                        }
                        "minecraft:grass_block"
                        | "minecraft:dirt"
                        | "minecraft:podzol"
                        | "minecraft:moss_block" => {
                            let choice = match (h / 10_000) % 4 {
                                0 => "minecraft:short_grass",
                                1 => "minecraft:dandelion",
                                2 => "minecraft:poppy",
                                _ => "minecraft:short_grass",
                            };
                            Some(choice)
                        }
                        _ => None,
                    };
                    if let Some(state) = flora_state {
                        writes.insert(
                            above,
                            StoredBlock {
                                state: state.to_owned(),
                                nbt: None,
                            },
                        );
                    }
                }
                break;
            }
        }
    }

    let job = ctx
        .service
        .engine
        .rewrite_where(ctx.world, &selection, "flora", move |pos, _| {
            writes.get(&pos).cloned()
        })?;
    ctx.queue_or_run(job, true)
}

pub(super) fn tree_materials(tree_type: &str) -> Result<(&'static str, &'static str)> {
    match tree_type.to_ascii_lowercase().as_str() {
        "tree" | "oak" | "bigtree" | "large_oak" => {
            Ok(("minecraft:oak_log", "minecraft:oak_leaves"))
        }
        "birch" | "tall_birch" => Ok(("minecraft:birch_log", "minecraft:birch_leaves")),
        "spruce" | "pine" | "redwood" | "tall_redwood" | "mega_redwood" => {
            Ok(("minecraft:spruce_log", "minecraft:spruce_leaves"))
        }
        "jungle" | "small_jungle" | "jungle_bush" => {
            Ok(("minecraft:jungle_log", "minecraft:jungle_leaves"))
        }
        "acacia" => Ok(("minecraft:acacia_log", "minecraft:acacia_leaves")),
        "dark_oak" | "darkoak" => Ok(("minecraft:dark_oak_log", "minecraft:dark_oak_leaves")),
        "cherry" => Ok(("minecraft:cherry_log", "minecraft:cherry_leaves")),
        "mangrove" => Ok(("minecraft:mangrove_log", "minecraft:mangrove_leaves")),
        "azalea" => Ok(("minecraft:oak_log", "minecraft:azalea_leaves")),
        "crimson" | "crimson_fungus" => {
            Ok(("minecraft:crimson_stem", "minecraft:nether_wart_block"))
        }
        "warped" | "warped_fungus" => Ok(("minecraft:warped_stem", "minecraft:warped_wart_block")),
        _ => Err(WorldEditError::Usage(format!(
            "unknown tree type '{tree_type}'"
        ))),
    }
}

pub(super) fn place_tree_blocks(
    base: IVec3,
    log: &str,
    leaves: &str,
    bounds: &CuboidSelection,
    writes: &mut HashMap<IVec3, StoredBlock>,
) {
    let trunk_height = 4;
    for dy in 0..trunk_height {
        let pos = base + IVec3::new(0, dy, 0);
        if bounds.contains(pos) {
            writes.insert(
                pos,
                StoredBlock {
                    state: log.to_owned(),
                    nbt: None,
                },
            );
        }
    }
    for dy in (trunk_height - 1)..=(trunk_height + 1) {
        let radius: i32 = if dy == trunk_height + 1 { 1 } else { 2 };
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if dx == 0 && dz == 0 && dy < trunk_height {
                    continue;
                }
                if dx.abs() == radius && dz.abs() == radius && dy == trunk_height + 1 {
                    continue;
                }
                let pos = base + IVec3::new(dx, dy, dz);
                if bounds.contains(pos) && !writes.contains_key(&pos) {
                    writes.insert(
                        pos,
                        StoredBlock {
                            state: leaves.to_owned(),
                            nbt: None,
                        },
                    );
                }
            }
        }
    }
}

fn forest(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//forest [type] [density]";
    if ctx.args.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let tree_type = ctx.args.first().map(String::as_str).unwrap_or("oak");
    let (log, leaves) = tree_materials(tree_type)?;
    let density = match ctx.args.get(1) {
        Some(raw) => parse_density(raw, usage)?,
        None => 5.0,
    };

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_selection_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    let mut trunks: Vec<(i32, i32)> = Vec::new();
    for z in min.z..=max.z {
        for x in min.x..=max.x {
            if trunks
                .iter()
                .any(|&(tx, tz)| (tx - x).abs() <= 2 && (tz - z).abs() <= 2)
            {
                continue;
            }
            for y in (min.y..max.y).rev() {
                let ground = IVec3::new(x, y, z);
                let above = IVec3::new(x, y + 1, z);
                if !is_air_block(ctx.world.stored_block(above).as_ref()) {
                    continue;
                }
                let Some(block) = ctx.world.stored_block(ground) else {
                    continue;
                };
                let Ok(parsed) = parse_block_state(&block.state) else {
                    continue;
                };
                if parsed.is_air() {
                    continue;
                }
                if matches!(
                    parsed.name.as_str(),
                    "minecraft:grass_block"
                        | "minecraft:dirt"
                        | "minecraft:podzol"
                        | "minecraft:moss_block"
                ) {
                    let h = coord_hash(x, y, z, 0xF0E5);
                    let roll = (h % 10_000) as f64 / 100.0;
                    if roll < density {
                        trunks.push((x, z));
                        place_tree_blocks(above, log, leaves, &selection, &mut writes);
                    }
                }
                break;
            }
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "forest", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn naturalize(ctx: &mut CommandContext<'_>) -> Result<()> {
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let max_y = selection.max().y;
    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "naturalize", move |pos, _| {
                let state = if max_y - pos.y < 3 {
                    "minecraft:dirt"
                } else {
                    "minecraft:stone"
                };
                Some(StoredBlock {
                    state: state.to_owned(),
                    nbt: None,
                })
            })?;
    ctx.queue_or_run(job, true)
}

fn regen(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//regen [-bc] [seed]";
    let mut regen_biomes = false;
    let mut positional = Vec::new();
    for arg in ctx.args {
        if let Some(rest) = arg.strip_prefix('-')
            && !rest.is_empty()
            && rest.chars().all(|c| matches!(c, 'b' | 'c'))
        {
            for ch in rest.chars() {
                if ch == 'b' {
                    regen_biomes = true;
                }
            }
        } else {
            positional.push(arg.as_str());
        }
    }
    if positional.len() > 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let seed: u64 = match positional.first() {
        Some(raw) => raw.parse::<i64>().map(|v| v as u64).unwrap_or_else(|_| {
            raw.bytes().fold(0x517C_C1B7_2722_0A95u64, |acc, b| {
                acc.wrapping_mul(31).wrapping_add(u64::from(b))
            })
        }),
        None => ctx
            .world
            .world_id()
            .bytes()
            .fold(0x517C_C1B7_2722_0A95u64, |acc, b| {
                acc.wrapping_mul(31).wrapping_add(u64::from(b))
            }),
    };

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_selection_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let span_y = (max.y - min.y).max(1);
    let base_surface = min.y + span_y / 2;

    if regen_biomes {
        let biome = BiomeId::new("minecraft:plains");
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                for x in min.x..=max.x {
                    let _ = ctx.world.set_biome(IVec3::new(x, y, z), &biome)?;
                }
            }
        }
    }

    let job = ctx
        .service
        .engine
        .rewrite_where(ctx.world, &selection, "regen", move |pos, _| {
            let h = (coord_hash(pos.x, 0, pos.z, seed) % 3) as i32 - 1;
            let surface = (base_surface + h).clamp(min.y, max.y);
            let state = if pos.y > surface {
                "minecraft:air"
            } else if pos.y == surface {
                "minecraft:grass_block"
            } else if pos.y >= surface - 2 {
                "minecraft:dirt"
            } else {
                "minecraft:stone"
            };
            Some(StoredBlock {
                state: state.to_owned(),
                nbt: None,
            })
        })?;
    ctx.queue_or_run(job, true)
}

fn smooth(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//smooth [iterations] [mask]";
    let mut iterations = 1;
    let mut index = 0;
    if let Some(raw) = ctx.args.first()
        && let Ok(value) = raw.parse::<i32>()
    {
        if value < 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        iterations = value.min(100);
        index = 1;
    }
    let mask = match ctx.args.get(index) {
        Some(raw) => Some(parse_mask(raw)?),
        None => None,
    };
    if ctx.args.len() > index + 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_selection_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let mut heights: HashMap<(i32, i32), i32> = HashMap::new();
    let mut original_heights: HashMap<(i32, i32), i32> = HashMap::new();
    let mut columns: HashMap<(i32, i32), Vec<(i32, StoredBlock)>> = HashMap::new();
    for z in min.z..=max.z {
        for x in min.x..=max.x {
            let mut found = None;
            let mut col = Vec::new();
            for y in min.y..=max.y {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = ctx.world.stored_block(pos) {
                    col.push((y, block));
                }
            }
            for (y, before) in col.iter().rev() {
                let Ok(parsed) = parse_block_state(&before.state) else {
                    continue;
                };
                if parsed.is_air() {
                    continue;
                }
                if mask.as_ref().is_some_and(|m| !mask_matches(m, &parsed)) {
                    break;
                }
                found = Some(*y);
                break;
            }
            if let Some(y) = found {
                heights.insert((x, z), y);
                original_heights.insert((x, z), y);
                columns.insert((x, z), col);
            }
        }
    }

    for _ in 0..iterations {
        let mut next = HashMap::with_capacity(heights.len());
        for &(x, z) in heights.keys() {
            let mut total = 0.0f64;
            let mut count = 0.0f64;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some(neighbour) = heights.get(&(x + dx, z + dz)) {
                        total += f64::from(*neighbour);
                        count += 1.0;
                    }
                }
            }
            let avg = (total / count.max(1.0)).round() as i32;
            next.insert((x, z), avg.clamp(min.y, max.y));
        }
        heights = next;
    }

    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    for (&(x, z), &target) in &heights {
        let Some(&orig) = original_heights.get(&(x, z)) else {
            continue;
        };
        let delta = target - orig;
        if delta == 0 {
            continue;
        }
        let col_map: HashMap<i32, &StoredBlock> = columns
            .get(&(x, z))
            .map(|c| c.iter().map(|(y, b)| (*y, b)).collect())
            .unwrap_or_default();
        let bottom_fill = col_map
            .get(&min.y)
            .map(|b| (*b).clone())
            .filter(|b| !is_air_block(Some(b)))
            .unwrap_or(StoredBlock {
                state: "minecraft:stone".to_owned(),
                nbt: None,
            });
        for y in min.y..=max.y {
            let pos = IVec3::new(x, y, z);
            if y > target {
                if let Some(existing) = col_map.get(&y)
                    && !is_air_block(Some(existing))
                {
                    let allowed = mask.as_ref().is_none_or(|m| {
                        parse_block_state(&existing.state)
                            .ok()
                            .is_some_and(|s| mask_matches(m, &s))
                    });
                    if allowed {
                        writes.insert(
                            pos,
                            StoredBlock {
                                state: "minecraft:air".to_owned(),
                                nbt: None,
                            },
                        );
                    }
                }
            } else {
                let src_y = y - delta;
                let replacement = col_map
                    .get(&src_y)
                    .map(|b| (*b).clone())
                    .filter(|b| !is_air_block(Some(b)))
                    .unwrap_or_else(|| bottom_fill.clone());
                writes.insert(pos, replacement);
            }
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "smooth", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn snow_layers(block: &StoredBlock) -> Option<i32> {
    let parsed = parse_block_state(&block.state).ok()?;
    if parsed.name != "minecraft:snow" {
        return None;
    }
    let layers = parsed
        .properties
        .get("layers")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(1);
    Some(layers.clamp(1, 8))
}

fn snowsmooth(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//snowsmooth [iterations] [-l <snowBlockCount>] [-m <mask>]";
    let mut iterations = 1i32;
    let mut snow_block_count = 1i32;
    let mut mask: Option<BlockMask> = None;
    let mut positional = Vec::new();
    let mut idx = 0;
    while idx < ctx.args.len() {
        let arg = &ctx.args[idx];
        if arg == "-l" {
            idx += 1;
            let raw = ctx
                .args
                .get(idx)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            snow_block_count = parse_i32(raw, usage)?.max(0);
        } else if arg == "-m" {
            idx += 1;
            let raw = ctx
                .args
                .get(idx)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            mask = Some(parse_mask(raw)?);
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else {
            positional.push(arg.as_str());
        }
        idx += 1;
    }
    if positional.len() > 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    if let Some(raw) = positional.first() {
        let value = parse_i32(raw, usage)?;
        if value < 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        iterations = value.min(100);
    }

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_selection_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let mut heights: HashMap<(i32, i32), f64> = HashMap::new();
    let mut base_y: HashMap<(i32, i32), i32> = HashMap::new();
    for z in min.z..=max.z {
        for x in min.x..=max.x {
            for y in (min.y..=max.y).rev() {
                let pos = IVec3::new(x, y, z);
                let Some(before) = ctx.world.stored_block(pos) else {
                    continue;
                };
                let Ok(parsed) = parse_block_state(&before.state) else {
                    continue;
                };
                if parsed.is_air() {
                    continue;
                }
                if mask.as_ref().is_some_and(|m| !mask_matches(m, &parsed)) {
                    break;
                }
                let h = if let Some(layers) = snow_layers(&before) {
                    f64::from(y) + f64::from(layers) / 8.0
                } else {
                    f64::from(y + 1)
                };
                heights.insert((x, z), h);
                base_y.insert((x, z), y);
                break;
            }
        }
    }

    for _ in 0..iterations {
        let mut next = HashMap::with_capacity(heights.len());
        for &(x, z) in heights.keys() {
            let mut total = 0.0f64;
            let mut count = 0.0f64;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some(&neighbour) = heights.get(&(x + dx, z + dz)) {
                        total += neighbour;
                        count += 1.0;
                    }
                }
            }
            next.insert((x, z), total / count.max(1.0));
        }
        heights = next;
    }

    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    for (&(x, z), &target_h) in &heights {
        let total_layers = (target_h * 8.0).round() as i32;
        let full_y = total_layers.div_euclid(8);
        let rem_layers = total_layers.rem_euclid(8);
        let top_y = if rem_layers > 0 { full_y } else { full_y - 1 };
        let orig_y = base_y.get(&(x, z)).copied().unwrap_or(min.y);
        let start_y = orig_y.min(top_y).max(min.y);

        for y in start_y..=max.y {
            let pos = IVec3::new(x, y, z);
            if y > top_y {
                writes.insert(
                    pos,
                    StoredBlock {
                        state: "minecraft:air".to_owned(),
                        nbt: None,
                    },
                );
            } else if y == full_y && rem_layers > 0 {
                writes.insert(
                    pos,
                    StoredBlock {
                        state: format!("minecraft:snow[layers={rem_layers}]"),
                        nbt: None,
                    },
                );
            } else if y >= full_y - snow_block_count && y < full_y {
                writes.insert(
                    pos,
                    StoredBlock {
                        state: "minecraft:snow_block".to_owned(),
                        nbt: None,
                    },
                );
            }
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "snowsmooth", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn update(ctx: &mut CommandContext<'_>) -> Result<()> {
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    let chunks = chunks_of(&selection);
    for chunk in &chunks {
        ctx.world.notify_chunk(*chunk, &[]);
    }
    ctx.reply(format!("Updated {} chunk(s)", chunks.len()));
    Ok(())
}

fn complete_line(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["-h"], ctx.current);
    }
    finish(out)
}

fn complete_deform(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["-c", "-o", "-r", "-l"], ctx.current);
    }
    finish(out)
}

fn complete_forest(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(
            &mut out,
            &[
                "oak", "birch", "spruce", "jungle", "acacia", "dark_oak", "cherry", "mangrove",
            ],
            ctx.current,
        );
    }
    finish(out)
}

fn complete_regen(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["-b", "-c", "-bc"], ctx.current);
    }
    finish(out)
}

fn complete_snowsmooth(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    push_prefix(&mut out, &["-l", "-m"], ctx.current);
    finish(out)
}

fn complete_expand(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index <= 1 {
        push_directions(&mut out, ctx.current, true);
    }
    finish(out)
}

fn complete_contract(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index <= 1 {
        push_directions(&mut out, ctx.current, false);
    }
    finish(out)
}

fn complete_shift_or_stack(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 1 {
        push_directions(&mut out, ctx.current, false);
    }
    finish(out)
}

fn complete_stack(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["-a", "-b", "-e", "-m", "-r", "-s"], ctx.current);
    } else {
        push_directions(&mut out, ctx.current, false);
    }
    finish(out)
}

fn complete_move(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["-a", "-b", "-e", "-m", "-r", "-s"], ctx.current);
    } else {
        push_directions(&mut out, ctx.current, false);
    }
    finish(out)
}
