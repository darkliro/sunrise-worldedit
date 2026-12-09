//! Clipboard commands: copy, cut, paste and transforms.

use crate::error::{Result, WorldEditError};
use crate::pattern::{mask_matches, parse_block_state, parse_mask, parse_pattern};
use crate::types::{
    BlockMask, BlockPattern, CopyOptions, CuboidSelection, FlipAxis, PasteOptions, Rotation3,
};

use super::args::{air_pattern, parse_i32};
use super::completion::{FLIP_DIRECTIONS, finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::flags::parse_paste_args;
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//copy",
        &["/copy"],
        &["//copy [-e] [-b] [-m <mask>]"],
        "sunrise.worldedit.copy",
        copy,
    ),
    CommandSpec::new(
        "//cut",
        &["/cut"],
        &["//cut [leavePattern] [-e] [-b] [-m <mask>]"],
        "sunrise.worldedit.cut",
        cut,
    ),
    CommandSpec::new(
        "//paste",
        &["/paste"],
        &["//paste [-a] [-b] [-e] [-o] [-s] [-n] [-v] [-m <mask>]"],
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
    CommandSpec::new(
        "/clearclipboard",
        &[],
        &["/clearclipboard"],
        "sunrise.worldedit.clearclipboard",
        clearclipboard,
    ),
    CommandSpec::new(
        "//revolve",
        &[],
        &["//revolve <copies> [-m <mask>] [-r] [-e] [-b]"],
        "sunrise.worldedit.revolve",
        revolve,
    )
    .with_completion(|ctx| complete_flags(ctx, &["-m", "-r", "-e", "-b"])),
];

fn copy(ctx: &mut CommandContext<'_>) -> Result<()> {
    copy_or_cut(ctx, true)
}

fn cut(ctx: &mut CommandContext<'_>) -> Result<()> {
    copy_or_cut(ctx, false)
}

struct ParsedCopyCut {
    options: CopyOptions,
    mask: Option<BlockMask>,
    leave_pattern: Option<BlockPattern>,
}

fn parse_copy_cut_args(args: &[String], allow_leave_pattern: bool) -> Result<ParsedCopyCut> {
    let usage = if allow_leave_pattern {
        "//cut [leavePattern] [-e] [-b] [-m <mask>]"
    } else {
        "//copy [-e] [-b] [-m <mask>]"
    };
    let mut options = CopyOptions::default();
    let mut mask: Option<BlockMask> = None;
    let mut leave_pattern: Option<BlockPattern> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "-m" {
            i += 1;
            let raw = args
                .get(i)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            mask = Some(parse_mask(raw)?);
        } else if let Some(flags) = arg.strip_prefix('-')
            && !flags.is_empty()
        {
            for ch in flags.chars() {
                match ch {
                    'e' => options.entities = true,
                    'b' => options.biomes = true,
                    _ => return Err(WorldEditError::Usage(usage.to_owned())),
                }
            }
        } else if allow_leave_pattern && leave_pattern.is_none() {
            leave_pattern = Some(parse_pattern(arg)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        i += 1;
    }
    Ok(ParsedCopyCut {
        options,
        mask,
        leave_pattern,
    })
}

fn filter_clipboard_with_mask(
    world: &dyn crate::world::WorldEditWorld,
    selection: &CuboidSelection,
    clipboard: &mut crate::types::Clipboard,
    mask: &BlockMask,
) -> Result<u64> {
    let min = selection.min();
    let mut kept = 0u64;
    for pos in selection.iter() {
        let state = world
            .block_state(pos)
            .unwrap_or_else(|| "minecraft:air".to_owned());
        let matched = parse_block_state(&state)
            .map(|parsed| mask_matches(mask, &parsed))
            .unwrap_or(false);
        if matched {
            kept += 1;
        } else {
            let rel = pos - min;
            clipboard.block.set_state(rel, "minecraft:air")?;
            clipboard.block.block_entities.retain(|(p, _)| *p != rel);
        }
    }
    Ok(kept)
}

fn copy_or_cut(ctx: &mut CommandContext<'_>, copy: bool) -> Result<()> {
    let parsed = parse_copy_cut_args(ctx.args, !copy)?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let volume = selection.volume();
    let placement = ctx
        .service
        .positions
        .get(ctx.player)
        .copied()
        .unwrap_or_else(|| selection.min());
    if copy {
        let mut clipboard = ctx.service.engine.copy_with_options(
            ctx.world,
            &selection,
            placement,
            parsed.options,
        )?;
        let count = if let Some(ref mask) = parsed.mask {
            filter_clipboard_with_mask(ctx.world, &selection, &mut clipboard, mask)?
        } else {
            volume
        };
        ctx.service
            .sessions
            .clipboards
            .insert(ctx.player.to_owned(), clipboard);
        ctx.reply(format!("Copied {count} blocks"));
    } else {
        let (mut base_job, mut clipboard) = ctx.service.engine.cut_with_options(
            ctx.world,
            &selection,
            placement,
            parsed.options,
            "cut",
        )?;
        let count = if let Some(ref mask) = parsed.mask {
            filter_clipboard_with_mask(ctx.world, &selection, &mut clipboard, mask)?
        } else {
            volume
        };
        let job = if parsed.mask.is_some() || parsed.leave_pattern.is_some() {
            let leave = parsed.leave_pattern.unwrap_or_else(air_pattern);
            let mut replaced = ctx.service.engine.replace(
                ctx.world,
                &selection,
                parsed.mask.as_ref(),
                &leave,
                "cut",
            )?;
            if !base_job.pre_entity_removals.is_empty() {
                replaced.pre_entity_removals = std::mem::take(&mut base_job.pre_entity_removals);
                replaced.done = false;
            }
            replaced
        } else {
            base_job
        };
        ctx.service
            .sessions
            .clipboards
            .insert(ctx.player.to_owned(), clipboard);
        ctx.queue_or_run(job, true)?;
        ctx.reply(format!("Cut {count} blocks"));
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

fn clearclipboard(ctx: &mut CommandContext<'_>) -> Result<()> {
    if !ctx.args.is_empty() {
        return Err(WorldEditError::Usage("/clearclipboard".to_owned()));
    }
    if ctx.service.sessions.clipboards.remove(ctx.player).is_some() {
        ctx.reply("Clipboard cleared");
    } else {
        ctx.reply("No clipboard to clear");
    }
    Ok(())
}

fn revolve(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "//revolve <copies> [-m <mask>] [-r] [-e] [-b]";
    let mut copies = None;
    let mut options = PasteOptions::default();
    let mut rotate_source = false;
    let mut index = 0;
    while index < ctx.args.len() {
        let arg = ctx.args[index].as_str();
        match arg {
            "-r" => rotate_source = true,
            "-e" => options.entities = true,
            "-b" => options.biomes = true,
            "-m" => {
                index += 1;
                let mask = ctx
                    .args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                options.source_mask = Some(crate::pattern::parse_mask(mask)?);
            }
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            other => {
                if copies.is_some() {
                    return Err(WorldEditError::Usage(usage.to_owned()));
                }
                copies = Some(parse_i32(other, usage)?);
            }
        }
        index += 1;
    }
    let copies = copies.ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
    if !(1..=4).contains(&copies) || 4 % copies != 0 {
        return Err(WorldEditError::Usage(
            "//revolve <copies> [-m <mask>] [-r] [-e] [-b] (copies divides 4; block rotations are quarter turns)"
                .to_owned(),
        ));
    }
    let clipboard = ctx
        .service
        .sessions
        .clipboard(ctx.player)
        .cloned()
        .ok_or(WorldEditError::NoClipboard)?;
    if options.entities {
        let caps = ctx.world.capabilities();
        caps.require("entities", caps.entities)?;
    }
    if options.biomes {
        let caps = ctx.world.capabilities();
        caps.require("biomes", caps.biomes)?;
    }
    let destination = clipboard.origin;
    let step = 360 / copies;
    for copy in 0..copies {
        let mut rotated = clipboard.clone();
        if copy > 0 {
            let rotation = Rotation3::from_degrees(step * copy, 0, 0)
                .expect("revolve steps stay on quarter turns");
            ctx.service
                .engine
                .rotate_clipboard3(&mut rotated, rotation)?;
        }
        let (job, _) = ctx.service.engine.paste_with_selection(
            ctx.world,
            &rotated,
            destination,
            options.clone(),
            "revolve",
        )?;
        ctx.queue_or_run(job, true)?;
    }
    if rotate_source {
        let rotation =
            Rotation3::from_degrees(step, 0, 0).expect("revolve steps stay on quarter turns");
        if let Some(stored) = ctx.service.sessions.clipboards.get_mut(ctx.player) {
            ctx.service.engine.rotate_clipboard3(stored, rotation)?;
        }
    }
    ctx.reply(format!("Revolved clipboard {copies} time(s)"));
    Ok(())
}

fn complete_flip(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, FLIP_DIRECTIONS, ctx.current);
    }
    finish(out)
}

fn complete_flags(ctx: &CompletionContext<'_>, flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.current.starts_with('-') {
        push_prefix(&mut out, flags, ctx.current);
    }
    finish(out)
}
