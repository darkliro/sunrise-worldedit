//! Clipboard commands: copy, cut, paste and transforms.

use crate::error::{Result, WorldEditError};
use crate::types::{CuboidSelection, FlipAxis, Rotation3};

use super::args::air_pattern;
use super::completion::{FLIP_DIRECTIONS, finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::flags::{parse_copy_flags, parse_paste_args};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//copy",
        &["/copy"],
        &["//copy [-e] [-b]"],
        "sunrise.worldedit.copy",
        copy,
    ),
    CommandSpec::new(
        "//cut",
        &["/cut"],
        &["//cut [-e] [-b]"],
        "sunrise.worldedit.cut",
        cut,
    ),
    CommandSpec::new(
        "//paste",
        &["/paste"],
        &["//paste [-a] [-o] [-s] [-n] [-v] [-m <mask>]"],
        "sunrise.worldedit.paste",
        paste,
    ),
    CommandSpec::new(
        "//rotate",
        &["/rotate"],
        &["//rotate <y> [x] [z]"],
        "sunrise.worldedit.rotate",
        rotate,
    ),
    CommandSpec::new(
        "//flip",
        &["/flip"],
        &["//flip [north|south|east|west|up|down]"],
        "sunrise.worldedit.flip",
        flip,
    )
    .with_completion(complete_flip),
];

fn copy(ctx: &mut CommandContext<'_>) -> Result<()> {
    copy_or_cut(ctx, true)
}

fn cut(ctx: &mut CommandContext<'_>) -> Result<()> {
    copy_or_cut(ctx, false)
}

fn copy_or_cut(ctx: &mut CommandContext<'_>, copy: bool) -> Result<()> {
    let notes = parse_copy_flags(ctx.args)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let volume = selection.volume();
    let placement = ctx
        .service
        .positions
        .get(ctx.player)
        .copied()
        .unwrap_or_else(|| selection.min());
    let clipboard = ctx
        .service
        .engine
        .copy_with_origin(ctx.world, &selection, placement)?;
    ctx.service
        .sessions
        .clipboards
        .insert(ctx.player.to_owned(), clipboard);
    if copy {
        ctx.reply(format!("Copied {volume} blocks"));
    } else {
        let air = air_pattern();
        let job = ctx.service.engine.set(ctx.world, &selection, &air, "cut")?;
        ctx.queue_or_run(job, true)?;
        ctx.reply(format!("Cut {volume} blocks"));
    }
    if notes.entities || notes.biomes {
        ctx.reply("entities/biomes are not copied by this engine");
    }
    Ok(())
}

fn paste(ctx: &mut CommandContext<'_>) -> Result<()> {
    let parsed = parse_paste_args(ctx.args)?;
    let clipboard = ctx
        .service
        .sessions
        .clipboard(ctx.player)
        .cloned()
        .ok_or(WorldEditError::NoClipboard)?;
    let destination = if parsed.options.at_origin {
        clipboard.origin
    } else {
        ctx.service
            .positions
            .get(ctx.player)
            .copied()
            .unwrap_or(clipboard.origin)
    };
    let (job, selection) = ctx.service.engine.paste_with_selection(
        ctx.world,
        &clipboard,
        destination,
        parsed.options.clone(),
        "paste",
    )?;
    if parsed.options.preview {
        let cells = selection.as_ref().map_or(0, CuboidSelection::volume);
        if let Some(selection) = selection {
            ctx.service.set_selection(ctx.player, selection);
        }
        ctx.reply(format!("Preview: {cells} blocks"));
    } else {
        if parsed.options.select_after
            && let Some(selection) = selection.clone()
        {
            ctx.service.set_selection(ctx.player, selection);
        }
        ctx.queue_or_run(job, true)?;
    }
    if parsed.entities || parsed.biomes {
        ctx.reply("entities/biomes are not pasted by this engine");
    }
    Ok(())
}

fn rotate(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.is_empty() {
        return Err(WorldEditError::Usage(
            "//rotate <y> [x] [z] (multiples of 90)".to_owned(),
        ));
    }
    let y = super::args::parse_i32(&ctx.args[0], "//rotate <y> [x] [z]")?;
    let x = ctx
        .args
        .get(1)
        .map(|raw| super::args::parse_i32(raw, "//rotate <y> [x] [z]"))
        .transpose()?
        .unwrap_or(0);
    let z = ctx
        .args
        .get(2)
        .map(|raw| super::args::parse_i32(raw, "//rotate <y> [x] [z]"))
        .transpose()?
        .unwrap_or(0);
    let rotation = Rotation3::from_degrees(y, x, z).ok_or_else(|| {
        WorldEditError::Usage("//rotate <y> [x] [z] (multiples of 90)".to_owned())
    })?;
    let service = &mut *ctx.service;
    let clipboard = service
        .sessions
        .clipboards
        .get_mut(ctx.player)
        .ok_or(WorldEditError::NoClipboard)?;
    service.engine.rotate_clipboard3(clipboard, rotation)?;
    ctx.reply(format!("Clipboard rotated by {y} degrees"));
    Ok(())
}

fn flip(ctx: &mut CommandContext<'_>) -> Result<()> {
    let axis = match ctx.args.first().map(|arg| arg.to_ascii_lowercase()) {
        None => ctx
            .facing_direction()
            .map(flip_axis_for)
            .unwrap_or(FlipAxis::NorthSouth),
        Some(direction) => match direction.as_str() {
            "north" | "south" => FlipAxis::NorthSouth,
            "east" | "west" => FlipAxis::EastWest,
            "up" | "down" => FlipAxis::UpDown,
            _ => {
                return Err(WorldEditError::Usage(
                    "//flip [north|south|east|west|up|down]".to_owned(),
                ));
            }
        },
    };
    let service = &mut *ctx.service;
    let clipboard = service
        .sessions
        .clipboards
        .get_mut(ctx.player)
        .ok_or(WorldEditError::NoClipboard)?;
    service.engine.flip_clipboard(clipboard, axis)?;
    let label = match axis {
        FlipAxis::NorthSouth => "north-south",
        FlipAxis::EastWest => "east-west",
        FlipAxis::UpDown => "up-down",
    };
    ctx.reply(format!("Clipboard flipped {label}"));
    Ok(())
}

fn flip_axis_for(direction: super::args::AxisDirection) -> FlipAxis {
    match direction {
        super::args::AxisDirection::North | super::args::AxisDirection::South => {
            FlipAxis::NorthSouth
        }
        super::args::AxisDirection::East | super::args::AxisDirection::West => FlipAxis::EastWest,
        super::args::AxisDirection::Up | super::args::AxisDirection::Down => FlipAxis::UpDown,
    }
}

fn complete_flip(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, FLIP_DIRECTIONS, ctx.current);
    }
    finish(out)
}
