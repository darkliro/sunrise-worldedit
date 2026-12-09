//! Region commands: selection shaping and block edits over a region.

use crate::error::{Result, WorldEditError};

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
