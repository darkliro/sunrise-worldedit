//! Region commands: selection shaping and block edits over a region.

use std::collections::{HashMap, HashSet};

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::pattern::{mask_matches, parse_block_state, parse_mask, parse_pattern};
use crate::types::StoredBlock;
use crate::world::chunks_of;

use super::args::{
    ExpandTarget, contract_selection, expand_selection, parse_expand, parse_hollow_args, parse_i32,
    pattern_argument, require_cuboid,
};
use super::completion::{finish, push_directions};
use super::context::{CommandContext, CompletionContext};
use super::flags::{parse_hv_amount, parse_move_args, parse_stack_args};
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
        &["//stack [-a] <count> [direction]"],
        "sunrise.worldedit.stack",
        stack,
    )
    .with_completion(complete_shift_or_stack),
    CommandSpec::new(
        "//move",
        &["/move"],
        &["//move [-a] <count> [direction] [leave-pattern]"],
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
        "//naturalize",
        &["/naturalize"],
        &["//naturalize"],
        "sunrise.worldedit.region.naturalize",
        naturalize,
    ),
    CommandSpec::new(
        "//smooth",
        &["/smooth"],
        &["//smooth [iterations] [mask]"],
        "sunrise.worldedit.region.smooth",
        smooth,
    ),
    CommandSpec::new(
        "//update",
        &["/update"],
        &["//update [sideEffectSet]"],
        "sunrise.worldedit.update",
        update,
    ),
];

fn shift(ctx: &mut CommandContext<'_>) -> Result<()> {
    let amount = parse_i32(
        ctx.args
            .first()
            .ok_or_else(|| WorldEditError::Usage("//shift <amount> [direction]".to_owned()))?,
        "//shift <amount> [direction]",
    )?;
    let direction = match ctx.args.get(1) {
        Some(raw) => super::args::parse_direction(raw)?,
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
            selection.pos1 = glam::IVec3::new(min.x, -64, min.z);
            selection.pos2 = glam::IVec3::new(max.x, 319, max.z);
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
        glam::IVec3::new(amount, 0, amount)
    } else if vertical && !horizontal {
        glam::IVec3::new(0, amount, 0)
    } else {
        glam::IVec3::splat(amount)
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
        (
            Some(crate::pattern::parse_mask(&ctx.args[0])?),
            &ctx.args[1],
        )
    };
    let pattern = crate::pattern::parse_pattern(pattern_arg)?;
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
    let job =
        ctx.service
            .engine
            .hollow(ctx.world, &selection, thickness, pattern.as_ref(), "hollow")?;
    ctx.queue_or_run(job, true)?;
    Ok(())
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

fn stack(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (ignore_air, count, direction) = parse_stack_args(ctx.args)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//stack")?;
    ctx.check_volume(&selection)?;
    let (job, resulting) = ctx.service.engine.stack(
        ctx.world,
        &selection,
        count,
        direction.vector(),
        ignore_air,
        "stack",
    )?;
    ctx.service.set_selection(ctx.player, resulting);
    ctx.queue_or_run(job, true)?;
    Ok(())
}

fn move_selection(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (ignore_air, count, direction, leave) = parse_move_args(ctx.args)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//move")?;
    ctx.check_volume(&selection)?;
    let offset = direction.vector() * count;
    let (job, resulting) = ctx.service.engine.move_selection(
        ctx.world,
        &selection,
        offset,
        leave.as_ref(),
        ignore_air,
        "move",
    )?;
    ctx.service.set_selection(ctx.player, resulting);
    ctx.queue_or_run(job, true)?;
    Ok(())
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
    let mut hollow = false;
    let mut positional = Vec::new();
    for arg in ctx.args {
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
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    require_cuboid(&selection, "//line")?;
    ctx.check_volume(&selection)?;

    let (start, end) = (selection.pos1, selection.pos2);
    let delta = end - start;
    let steps = delta.x.abs().max(delta.y.abs()).max(delta.z.abs()).max(1) * 4;
    let radius = (thickness - 1) / 2;
    let mut targets = HashSet::new();
    for step in 0..=steps {
        let t = step as f64 / steps as f64;
        let point = IVec3::new(
            (start.x as f64 + delta.x as f64 * t).round() as i32,
            (start.y as f64 + delta.y as f64 * t).round() as i32,
            (start.z as f64 + delta.z as f64 * t).round() as i32,
        );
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
    let job =
        ctx.service
            .engine
            .fill_where(ctx.world, &selection, &pattern, "line", move |pos, _| {
                Ok(targets.contains(&pos))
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
    let chunks = chunks_of(&selection);
    match ctx.world.ensure_chunks(&chunks) {
        crate::world::ChunkReadiness::Ready => {}
        crate::world::ChunkReadiness::Pending(missing) => {
            return Err(WorldEditError::ChunkPending(missing));
        }
        crate::world::ChunkReadiness::Failed(failed) => {
            return Err(WorldEditError::ChunkUnavailable(failed));
        }
    }

    let (min, max) = (selection.min(), selection.max());
    let mut heights: HashMap<(i32, i32), i32> = HashMap::new();
    let mut tops: HashMap<(i32, i32), StoredBlock> = HashMap::new();
    for z in min.z..=max.z {
        for x in min.x..=max.x {
            let mut found = None;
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
                if mask
                    .as_ref()
                    .is_some_and(|mask| !mask_matches(mask, &parsed))
                {
                    continue;
                }
                found = Some((y, before));
                break;
            }
            if let Some((y, before)) = found {
                heights.insert((x, z), y);
                tops.insert((x, z), before);
            }
        }
    }

    for _ in 0..iterations {
        let mut next = HashMap::with_capacity(heights.len());
        for &(x, z) in heights.keys() {
            let mut total = 0i64;
            let mut count = 0i64;
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some(neighbour) = heights.get(&(x + dx, z + dz)) {
                        total += i64::from(*neighbour);
                        count += 1;
                    }
                }
            }
            next.insert((x, z), (total / count.max(1)) as i32);
        }
        heights = next;
    }

    let targets = heights;
    let tops = tops;
    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "smooth", move |pos, before| {
                let &target = targets.get(&(pos.x, pos.z))?;
                let current_air = before
                    .and_then(|before| parse_block_state(&before.state).ok())
                    .is_none_or(|state| state.is_air());
                if pos.y > target {
                    return (!current_air).then(|| StoredBlock {
                        state: "minecraft:air".to_owned(),
                        nbt: None,
                    });
                }
                if pos.y == target {
                    return tops.get(&(pos.x, pos.z)).cloned();
                }
                if current_air {
                    return Some(StoredBlock {
                        state: "minecraft:stone".to_owned(),
                        nbt: None,
                    });
                }
                None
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
        super::completion::push_prefix(&mut out, &["-h"], ctx.current);
    }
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

fn complete_move(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index >= 1 {
        push_directions(&mut out, ctx.current, false);
    }
    finish(out)
}
