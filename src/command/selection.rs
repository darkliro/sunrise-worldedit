//! Selection commands: corners, shape, size and analysis.
//!
//! The family owns the whole "what am I about to edit" surface:
//!
//! * `//pos`, `//pos1`, `//pos2` and the `-s <selector>` shape flag;
//! * `//hpos1`/`//hpos2`, which need a host raycast (see [`hpos`] for the
//!   adapter hook they are waiting on);
//! * `//chunk`, with block/chunk coordinates and the `-s` whole-chunk expansion;
//! * `//trim`, which shrinks the selection to the blocks matching a mask;
//! * `//sel`, `//size`, `//count`, `//distr` and `//desel`.

use std::collections::BTreeMap;

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::model::region::RegionShape;
use crate::pattern::{parse_block_state, parse_mask};
use crate::types::{BlockMask, CuboidSelection, SelectionShape};
use crate::world::{ChunkReadiness, chunks_of};

use super::args::parse_i32;
use super::completion::{SELECTION_SHAPES, finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

/// The vanilla overworld build limits, matching `//expand vert` and the chunk
/// selection height. A host world with another dimension height can override
/// `WorldEditWorld::ensure_chunks` but not these bounds yet; the parity ledger
/// tracks the missing `world height` hook.
const WORLD_MIN_Y: i32 = -64;
const WORLD_MAX_Y: i32 = 319;
const HPOS_MAX_DISTANCE: f32 = 200.0;

/// The usage text `//sel` has always reported for an unknown selector.
const SEL_USAGE: &str = "//sel [cuboid|sphere|cylinder]";
const POS_USAGE: &str = "//pos [pos1] [pos2...] [-s <selector>]";
const CHUNK_USAGE: &str = "//chunk [-c] [-s] [x z]";
const SIZE_USAGE: &str = "//size [-c]";
const DISTR_USAGE: &str = "//distr [-c] [-d] [-p <page>] [-m <mask>]";

/// Mask spellings offered by completion. Arbitrary block ids stay typeable.
const MASK_COMPLETIONS: &[&str] = &[
    "#existing",
    "#solid",
    "#liquid",
    "#opaque",
    "air",
    "!air",
    "*",
];
const SELECTOR_FLAGS: &[&str] = &["-d"];
const CHUNK_FLAGS: &[&str] = &["-c", "-s"];
const DISTR_FLAGS: &[&str] = &["-c", "-d", "-m", "-p"];

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//pos1",
        &["/pos1"],
        &["//pos1 [x y z]"],
        "sunrise.worldedit.selection",
        pos1,
    )
    .with_completion(complete_position_1),
    CommandSpec::new(
        "//pos2",
        &["/pos2"],
        &["//pos2 [x y z]"],
        "sunrise.worldedit.selection",
        pos2,
    )
    .with_completion(complete_position_2),
    CommandSpec::new(
        "//pos",
        &["/pos"],
        &[POS_USAGE],
        "sunrise.worldedit.selection",
        pos,
    )
    .with_completion(complete_pos),
    CommandSpec::new(
        "//hpos1",
        &["/hpos1"],
        &["//hpos1"],
        "sunrise.worldedit.selection",
        hpos1,
    ),
    CommandSpec::new(
        "//hpos2",
        &["/hpos2"],
        &["//hpos2"],
        "sunrise.worldedit.selection",
        hpos2,
    ),
    CommandSpec::new(
        "//sel",
        &["/sel"],
        &["//sel [cuboid|sphere|cylinder] [-d]"],
        "sunrise.worldedit.selection",
        sel,
    )
    .with_completion(complete_sel),
    CommandSpec::new(
        "//chunk",
        &["/chunk"],
        &[CHUNK_USAGE],
        "sunrise.worldedit.selection",
        chunk,
    )
    .with_completion(complete_chunk),
    CommandSpec::new(
        "//trim",
        &["/trim"],
        &["//trim [mask]"],
        "sunrise.worldedit.selection",
        trim,
    )
    .with_completion(complete_mask),
    CommandSpec::new(
        "//size",
        &[],
        &[SIZE_USAGE],
        "sunrise.worldedit.selection",
        size,
    ),
    CommandSpec::new(
        "//count",
        &["/count"],
        &["//count [mask]"],
        "sunrise.worldedit.analysis",
        count,
    )
    .with_completion(complete_mask),
    CommandSpec::new(
        "//distr",
        &["/distr"],
        &[DISTR_USAGE],
        "sunrise.worldedit.analysis",
        distr,
    )
    .with_completion(complete_distr),
    CommandSpec::new(
        "//desel",
        &["/desel", "/;", "//deselect", "/deselect"],
        &["//desel"],
        "sunrise.worldedit.selection",
        desel,
    ),
    CommandSpec::new(
        "//toggleeditwand",
        &["/toggleeditwand"],
        &["/toggleeditwand"],
        "sunrise.worldedit.wand.toggle",
        toggleeditwand,
    ),
];

fn pos1(ctx: &mut CommandContext<'_>) -> Result<()> {
    position(ctx, true)
}

fn pos2(ctx: &mut CommandContext<'_>) -> Result<()> {
    position(ctx, false)
}

fn position(ctx: &mut CommandContext<'_>, first: bool) -> Result<()> {
    let pos = ctx.position_argument()?;
    store_corner(ctx, pos, first);
    report_corner(ctx, pos, first);
    Ok(())
}

/// Store one corner on the existing selection, or on a fresh one using the
/// session's shape and the current world.
fn store_corner(ctx: &mut CommandContext<'_>, pos: IVec3, first: bool) {
    let existing = ctx.service.sessions.selection(ctx.player).cloned();
    let world_id = existing
        .as_ref()
        .map(|selection| selection.world_id.clone())
        .unwrap_or_else(|| ctx.world.world_id().to_owned());
    let shape = ctx.service.sessions.shape(ctx.player);
    let mut selection = existing
        .unwrap_or_else(|| CuboidSelection::new(world_id.clone(), pos, pos).with_shape(shape));
    selection.world_id = world_id;
    if first {
        selection.pos1 = pos;
    } else {
        selection.pos2 = pos;
    }
    ctx.service.set_selection(ctx.player, selection);
}

fn report_corner(ctx: &mut CommandContext<'_>, pos: IVec3, first: bool) {
    let label = if first { 1 } else { 2 };
    ctx.reply(format!(
        "Position {label} set to ({}, {}, {})",
        pos.x, pos.y, pos.z
    ));
}

/// `//pos [pos1] [pos2...] [-s <selector>]`.
///
/// One coordinate group sets `pos1`, two set both corners, and no coordinates
/// use the player pose (both corners) or only retag the selection when `-s` is
/// given.
fn pos(ctx: &mut CommandContext<'_>) -> Result<()> {
    let parsed = parse_pos_args(ctx.args)?;
    if let Some(selector) = parsed.selector.as_deref() {
        let shape = selector_shape(selector)?;
        ctx.service.sessions.set_shape(ctx.player, shape);
        if parsed.pos1.is_none() && parsed.pos2.is_none() {
            let label = shape_label(shape);
            let message = selection_type_text(ctx, label);
            ctx.reply(message);
            return Ok(());
        }
    }

    let (first, second) = if parsed.pos1.is_none() && parsed.pos2.is_none() {
        if parsed.selector.is_some() {
            (None, None)
        } else {
            let pose = player_position(ctx)?;
            (Some(pose), Some(pose))
        }
    } else {
        (parsed.pos1, parsed.pos2)
    };

    if let Some(pos1) = first {
        store_corner(ctx, pos1, true);
        report_corner(ctx, pos1, true);
    }
    if let Some(pos2) = second {
        store_corner(ctx, pos2, false);
        report_corner(ctx, pos2, false);
    }
    Ok(())
}

struct PosArgs {
    pos1: Option<IVec3>,
    pos2: Option<IVec3>,
    selector: Option<String>,
}

/// Parse `//pos` coordinates (comma or space separated, one or two groups) and
/// the `-s <selector>` flag.
fn parse_pos_args(args: &[String]) -> Result<PosArgs> {
    let mut coordinates: Vec<&str> = Vec::new();
    let mut selector = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "-s" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| WorldEditError::Usage(POS_USAGE.to_owned()))?;
            selector = Some(value.to_ascii_lowercase());
        } else if let Some(value) = selector_flag_value(arg) {
            selector = Some(value.to_ascii_lowercase());
        } else {
            coordinates.extend(arg.split(',').filter(|part| !part.is_empty()));
        }
        index += 1;
    }
    if !coordinates.len().is_multiple_of(3) || coordinates.len() > 6 {
        return Err(WorldEditError::Usage(POS_USAGE.to_owned()));
    }
    let mut positions = Vec::new();
    for group in coordinates.chunks(3) {
        positions.push(IVec3::new(
            parse_i32(group[0], POS_USAGE)?,
            parse_i32(group[1], POS_USAGE)?,
            parse_i32(group[2], POS_USAGE)?,
        ));
    }
    Ok(PosArgs {
        pos1: positions.first().copied(),
        pos2: positions.get(1).copied(),
        selector,
    })
}

/// `-s<selector>` (no space) when the rest is a selector name, not a number.
fn selector_flag_value(arg: &str) -> Option<&str> {
    let rest = arg.strip_prefix("-s")?;
    if rest.is_empty() || rest.parse::<i32>().is_ok() || rest.contains(',') {
        return None;
    }
    Some(rest)
}

fn player_position(ctx: &CommandContext<'_>) -> Result<IVec3> {
    ctx.service
        .positions
        .get(ctx.player)
        .copied()
        .ok_or_else(|| {
            WorldEditError::Usage(
                "player position unknown; pass x y z or set the player pose".to_owned(),
            )
        })
}

/// `//hpos1` and `//hpos2` select the block the player is looking at.
///
/// The engine boundary has no targeting query yet, so these return a typed
/// [`WorldEditError::CapabilityUnavailable`] instead of guessing from the pose.
/// The host adapter hook they need is:
///
/// ```text
/// fn target_block(&self, player: &str, max_distance: f64) -> Option<IVec3>;
/// ```
///
/// added to `WorldEditWorld` (world.rs, architect-owned) and implemented by the
/// server adapter with the vanilla block raycast. Once it exists this handler
/// can share [`store_corner`] and report the hit position.
fn hpos1(ctx: &mut CommandContext<'_>) -> Result<()> {
    hpos(ctx, true)
}

fn hpos2(ctx: &mut CommandContext<'_>) -> Result<()> {
    hpos(ctx, false)
}

fn hpos(ctx: &mut CommandContext<'_>, first: bool) -> Result<()> {
    if !ctx.args.is_empty() {
        let usage = if first { "//hpos1" } else { "//hpos2" };
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let tracemask = ctx
        .service
        .sessions
        .player(ctx.player)
        .and_then(|session| session.tracemask.as_ref());
    let hit = match ctx
        .world
        .raycast_target(ctx.player, HPOS_MAX_DISTANCE, tracemask)
    {
        Ok(hit) => hit,
        Err(WorldEditError::CapabilityUnavailable(_)) => {
            return Err(WorldEditError::CapabilityUnavailable(
                "raycast target (target_block) for //hpos1 and //hpos2".to_owned(),
            ));
        }
        Err(err) => return Err(err),
    };
    let pos = hit.ok_or_else(|| WorldEditError::NotFound("block in sight".to_owned()))?;
    store_corner(ctx, pos, first);
    report_corner(ctx, pos, first);
    Ok(())
}

fn sel(ctx: &mut CommandContext<'_>) -> Result<()> {
    let mut requested = None;
    let mut set_default = false;
    for arg in ctx.args {
        if arg == "-d" {
            set_default = true;
        } else if arg.starts_with('-') {
            return Err(WorldEditError::Usage(SEL_USAGE.to_owned()));
        } else if requested.is_none() {
            // Keep the old behaviour: the first selector wins, extra words are
            // ignored rather than redefining the command for existing callers.
            requested = Some(arg.to_ascii_lowercase());
        }
    }

    if let Some(name) = requested.as_deref() {
        let shape = selector_shape(name)?;
        ctx.service.sessions.set_shape(ctx.player, shape);
    } else if set_default {
        ctx.service
            .sessions
            .set_shape(ctx.player, SelectionShape::Cuboid);
    }

    let shape = ctx.service.sessions.shape(ctx.player);
    let label = shape_label(shape);
    let message = if set_default {
        format!("Default selection type: {label}")
    } else {
        selection_type_text(ctx, label)
    };
    ctx.reply(message);
    Ok(())
}

/// Map a selector spelling to the shapes the selection model can store.
///
/// `model::region` knows ellipsoid, convex, polygon and extend, but
/// [`crate::types::SelectionShape`] (architect-owned) only has cuboid, sphere
/// and cylinder, so the others get a specific error rather than a generic one.
fn selector_shape(raw: &str) -> Result<SelectionShape> {
    match raw {
        "cuboid" => Ok(SelectionShape::Cuboid),
        "sphere" => Ok(SelectionShape::Sphere),
        "cylinder" => Ok(SelectionShape::Cylinder),
        other => match RegionShape::parse(other) {
            Ok(RegionShape::Cuboid) => Ok(SelectionShape::Cuboid),
            Ok(RegionShape::Sphere) => Ok(SelectionShape::Sphere),
            Ok(RegionShape::Cylinder) => Ok(SelectionShape::Cylinder),
            Ok(unsupported) => Err(WorldEditError::Usage(format!(
                "selection shape '{}' is not supported by this engine yet (supported: cuboid, sphere, cylinder)",
                unsupported.canonical_name()
            ))),
            Err(_) => Err(WorldEditError::Usage(SEL_USAGE.to_owned())),
        },
    }
}

fn shape_label(shape: SelectionShape) -> &'static str {
    match shape {
        SelectionShape::Cuboid => "cuboid",
        SelectionShape::Sphere => "sphere",
        SelectionShape::Cylinder => "cylinder",
    }
}

fn selection_type_text(ctx: &CommandContext<'_>, label: &str) -> String {
    match ctx.service.sessions.selection(ctx.player) {
        Some(selection) => format!("Selection type: {label} ({} blocks)", selection.volume()),
        None => format!("Selection type: {label}"),
    }
}

struct ChunkArgs {
    expand: bool,
    chunk_coords: bool,
    coords: Option<(i32, i32)>,
}

fn parse_chunk_args(args: &[String]) -> Result<ChunkArgs> {
    let mut expand = false;
    let mut chunk_coords = false;
    let mut coordinates: Vec<&str> = Vec::new();
    for arg in args {
        if arg.len() > 1
            && arg.starts_with('-')
            && arg[1..]
                .chars()
                .all(|flag| matches!(flag, 'c' | 'C' | 's' | 'S'))
        {
            for flag in arg[1..].chars() {
                match flag.to_ascii_lowercase() {
                    'c' => chunk_coords = true,
                    's' => expand = true,
                    _ => {}
                }
            }
            continue;
        }
        coordinates.extend(arg.split(',').filter(|part| !part.is_empty()));
    }
    let coords = match coordinates.len() {
        // `//chunk <x> <z>` and `//chunk <x>,<z>`, plus the full triple
        // `//chunk <x> <y> <z>` whose y is irrelevant to a chunk column.
        0 => None,
        2 => Some((
            parse_i32(coordinates[0], CHUNK_USAGE)?,
            parse_i32(coordinates[1], CHUNK_USAGE)?,
        )),
        3 => Some((
            parse_i32(coordinates[0], CHUNK_USAGE)?,
            parse_i32(coordinates[2], CHUNK_USAGE)?,
        )),
        _ => return Err(WorldEditError::Usage(CHUNK_USAGE.to_owned())),
    };
    Ok(ChunkArgs {
        expand,
        chunk_coords,
        coords,
    })
}

fn chunk(ctx: &mut CommandContext<'_>) -> Result<()> {
    let parsed = parse_chunk_args(ctx.args)?;
    let existing = ctx.service.sessions.selection(ctx.player).cloned();
    let anchor = match parsed.coords {
        Some((x, z)) if parsed.chunk_coords => (x, z),
        Some((x, z)) => (x.div_euclid(16), z.div_euclid(16)),
        None => match &existing {
            // Expanding a selection needs no player pose: the selection itself
            // says which chunks to cover.
            Some(selection) if parsed.expand => {
                let min = selection.min();
                (min.x.div_euclid(16), min.z.div_euclid(16))
            }
            _ => {
                let pose = player_position(ctx)?;
                (pose.x.div_euclid(16), pose.z.div_euclid(16))
            }
        },
    };

    let world_id = ctx.world.world_id().to_owned();
    let shape = ctx.service.sessions.shape(ctx.player);
    let (min_chunk, max_chunk) = if parsed.expand {
        let (mut min_chunk, mut max_chunk) = match &existing {
            Some(selection) => {
                let (min, max) = (selection.min(), selection.max());
                (
                    (min.x.div_euclid(16), min.z.div_euclid(16)),
                    (max.x.div_euclid(16), max.z.div_euclid(16)),
                )
            }
            None => (anchor, anchor),
        };
        min_chunk.0 = min_chunk.0.min(anchor.0);
        min_chunk.1 = min_chunk.1.min(anchor.1);
        max_chunk.0 = max_chunk.0.max(anchor.0);
        max_chunk.1 = max_chunk.1.max(anchor.1);
        (min_chunk, max_chunk)
    } else {
        (anchor, anchor)
    };

    let selection = CuboidSelection::new(
        world_id,
        IVec3::new(min_chunk.0 * 16, WORLD_MIN_Y, min_chunk.1 * 16),
        IVec3::new(max_chunk.0 * 16 + 15, WORLD_MAX_Y, max_chunk.1 * 16 + 15),
    )
    .with_shape(shape);
    ctx.service.set_selection(ctx.player, selection);

    if parsed.expand {
        ctx.reply(format!(
            "Selection expanded to chunks ({}, {}) - ({}, {})",
            min_chunk.0, min_chunk.1, max_chunk.0, max_chunk.1
        ));
    } else {
        ctx.reply(format!(
            "Selection set to chunk ({}, {})",
            anchor.0, anchor.1
        ));
    }
    Ok(())
}

fn trim(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("//trim [mask]".to_owned()));
    }
    let mask = ctx.args.first().map(|raw| parse_mask(raw)).transpose()?;
    let selection = ctx.selection_or_err()?;
    if selection.world_id != ctx.world.world_id() {
        return Err(WorldEditError::NotFound(format!(
            "selection in {} (current world is {})",
            selection.world_id,
            ctx.world.world_id()
        )));
    }
    ensure_selection_chunks(ctx, &selection)?;

    let mut bounds: Option<(IVec3, IVec3)> = None;
    for pos in selection.iter() {
        let Some(state) = ctx.world.block_state(pos) else {
            continue;
        };
        let Ok(parsed) = parse_block_state(&state) else {
            continue;
        };
        let matches = match &mask {
            Some(mask) => mask.matches(&parsed, &*ctx.world, 0),
            None => !parsed.is_air(),
        };
        if matches {
            bounds = Some(match bounds {
                Some((min, max)) => (min.min(pos), max.max(pos)),
                None => (pos, pos),
            });
        }
    }

    let Some((min, max)) = bounds else {
        ctx.reply("No matching blocks in the selection");
        return Ok(());
    };
    let trimmed =
        CuboidSelection::new(selection.world_id.clone(), min, max).with_shape(selection.shape);
    let volume = trimmed.volume();
    ctx.service.set_selection(ctx.player, trimmed);
    ctx.reply(format!(
        "Selection trimmed to ({}, {}, {}) - ({}, {}, {}) ({volume} blocks)",
        min.x, min.y, min.z, max.x, max.y, max.z
    ));
    Ok(())
}

/// Refuse to read a selection whose chunks are not loaded instead of silently
/// treating missing chunks as air.
fn ensure_selection_chunks(
    ctx: &mut CommandContext<'_>,
    selection: &CuboidSelection,
) -> Result<()> {
    let chunks = chunks_of(selection);
    match ctx.world.ensure_chunks(&chunks) {
        ChunkReadiness::Ready => Ok(()),
        ChunkReadiness::Pending(missing) => {
            ctx.world.release_chunks(&chunks);
            Err(WorldEditError::ChunkPending(missing))
        }
        ChunkReadiness::Failed(failed) => {
            ctx.world.release_chunks(&chunks);
            Err(WorldEditError::ChunkUnavailable(failed))
        }
    }
}

fn size(ctx: &mut CommandContext<'_>) -> Result<()> {
    let clipboard = match ctx.args {
        [] => false,
        [flag] if flag == "-c" => true,
        _ => return Err(WorldEditError::Usage(SIZE_USAGE.to_owned())),
    };
    if clipboard {
        let clipboard = ctx
            .service
            .sessions
            .clipboard(ctx.player)
            .ok_or(WorldEditError::NoClipboard)?;
        let size = clipboard.block.size;
        ctx.reply(format!(
            "Clipboard size: {}x{}x{} ({} blocks)",
            size.x,
            size.y,
            size.z,
            clipboard.block.cell_count()
        ));
        return Ok(());
    }
    let selection = ctx.selection_or_err()?;
    let size = selection.size();
    ctx.reply(format!(
        "Selection size: {}x{}x{} ({} blocks)",
        size.x,
        size.y,
        size.z,
        selection.volume()
    ));
    Ok(())
}

fn count(ctx: &mut CommandContext<'_>) -> Result<()> {
    let selection = ctx.selection_or_err()?;
    let mask = ctx.args.first().map(|raw| parse_mask(raw)).transpose()?;
    let count = ctx
        .service
        .engine
        .count(ctx.world, &selection, mask.as_ref())?;
    ctx.reply(if count == 0 {
        "No blocks matched".to_owned()
    } else {
        format!("{count} blocks matched")
    });
    Ok(())
}

struct DistrArgs {
    clipboard: bool,
    mask: Option<BlockMask>,
    page: Option<i32>,
}

fn parse_distr_args(args: &[String]) -> Result<DistrArgs> {
    let mut clipboard = false;
    let mut mask = None;
    let mut page = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg.len() > 1 && arg.starts_with('-') {
            let flags: Vec<char> = arg[1..].chars().collect();
            if flags
                .iter()
                .all(|flag| matches!(flag, 'c' | 'C' | 'd' | 'D'))
            {
                // `-d` asks for data values; this engine always reports full
                // canonical block states, so the flag is accepted as a no-op.
                for flag in flags {
                    if flag.eq_ignore_ascii_case(&'c') {
                        clipboard = true;
                    }
                }
                index += 1;
                continue;
            }
        }
        match arg {
            "-c" => clipboard = true,
            "-d" => {}
            "-p" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(DISTR_USAGE.to_owned()))?;
                let parsed = parse_i32(value, DISTR_USAGE)?;
                if parsed < 1 {
                    return Err(WorldEditError::Usage(DISTR_USAGE.to_owned()));
                }
                page = Some(parsed);
            }
            "-m" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(DISTR_USAGE.to_owned()))?;
                mask = Some(parse_mask(value)?);
            }
            other if other.starts_with("-m") && other.len() > 2 => {
                mask = Some(parse_mask(&other[2..])?);
            }
            other if other.starts_with("-p") && other.len() > 2 => {
                let parsed = parse_i32(&other[2..], DISTR_USAGE)?;
                if parsed < 1 {
                    return Err(WorldEditError::Usage(DISTR_USAGE.to_owned()));
                }
                page = Some(parsed);
            }
            _ => return Err(WorldEditError::Usage(DISTR_USAGE.to_owned())),
        }
        index += 1;
    }
    Ok(DistrArgs {
        clipboard,
        mask,
        page,
    })
}

fn distr(ctx: &mut CommandContext<'_>) -> Result<()> {
    let parsed = parse_distr_args(ctx.args)?;
    if parsed.page.is_some() {
        ctx.reply("Pagination is not available; showing every entry on one page");
    }

    let distribution = if parsed.clipboard {
        clipboard_distribution(ctx, parsed.mask.as_ref())?
    } else {
        let selection = ctx.selection_or_err()?;
        match parsed.mask.as_ref() {
            Some(mask) => selection_distribution(ctx, &selection, mask)?,
            None => ctx.service.engine.distribution(ctx.world, &selection)?,
        }
    };

    let total: u64 = distribution.values().sum();
    if total == 0 {
        ctx.reply("No blocks in the selection");
        return Ok(());
    }
    let mut entries: Vec<(String, u64)> = distribution.into_iter().collect();
    entries.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    for (state, count) in entries {
        let percent = count as f64 * 100.0 / total as f64;
        ctx.reply(format!("{percent:.1}% {state} ({count})"));
    }
    Ok(())
}

/// Count the clipboard palette, optionally only cells matching `mask`.
fn clipboard_distribution(
    ctx: &CommandContext<'_>,
    mask: Option<&BlockMask>,
) -> Result<BTreeMap<String, u64>> {
    let clipboard = ctx
        .service
        .sessions
        .clipboard(ctx.player)
        .ok_or(WorldEditError::NoClipboard)?;
    let mut counts = BTreeMap::new();
    for &palette_index in &clipboard.block.blocks {
        let Some(state) = clipboard.block.palette.get(palette_index as usize) else {
            continue;
        };
        let Ok(parsed) = parse_block_state(state) else {
            continue;
        };
        if let Some(mask) = mask
            && !mask.matches(&parsed, &*ctx.world, 0)
        {
            continue;
        }
        *counts.entry(parsed.canonical()).or_insert(0u64) += 1;
    }
    Ok(counts)
}

/// Count a selection's states, applying a source mask. Without a mask the
/// engine's own [`crate::editor::EditEngine::distribution`] is used so the
/// default output stays identical.
fn selection_distribution(
    ctx: &mut CommandContext<'_>,
    selection: &CuboidSelection,
    mask: &BlockMask,
) -> Result<BTreeMap<String, u64>> {
    if selection.world_id != ctx.world.world_id() {
        return Err(WorldEditError::NotFound(format!(
            "selection in {} (current world is {})",
            selection.world_id,
            ctx.world.world_id()
        )));
    }
    ensure_selection_chunks(ctx, selection)?;
    let mut counts = BTreeMap::new();
    for pos in selection.iter() {
        let Some(state) = ctx.world.block_state(pos) else {
            continue;
        };
        let Ok(parsed) = parse_block_state(&state) else {
            continue;
        };
        if !mask.matches(&parsed, &*ctx.world, 0) {
            continue;
        }
        *counts.entry(parsed.canonical()).or_insert(0u64) += 1;
    }
    Ok(counts)
}

fn desel(ctx: &mut CommandContext<'_>) -> Result<()> {
    ctx.service.sessions.selections.remove(ctx.player);
    ctx.service.visuals.remove(ctx.player);
    ctx.reply("Selection cleared");
    Ok(())
}

fn toggleeditwand(ctx: &mut CommandContext<'_>) -> Result<()> {
    if !ctx.args.is_empty() {
        return Err(WorldEditError::Usage("/toggleeditwand".to_owned()));
    }
    let session = ctx.service.sessions.player_mut(ctx.player);
    session.edit_wand_enabled = !session.edit_wand_enabled;
    let state = if session.edit_wand_enabled {
        "enabled"
    } else {
        "disabled"
    };
    ctx.reply(format!("Edit wand {state}"));
    Ok(())
}

// ---------------------------------------------------------------------------
// Completion
// ---------------------------------------------------------------------------

/// The previous complete argument, when there is one (`tokens[0]` is the
/// command itself).
fn previous<'a>(ctx: &'a CompletionContext<'_>) -> Option<&'a str> {
    ctx.tokens.get(ctx.arg_index).map(String::as_str)
}

fn push_masks(out: &mut Vec<String>, current: &str) {
    push_prefix(out, MASK_COMPLETIONS, current);
}

fn push_pose(out: &mut Vec<String>, ctx: &CompletionContext<'_>, comma_group: bool) {
    let Some(pos) = ctx.service.positions.get(ctx.player) else {
        return;
    };
    let candidate = if comma_group {
        format!("{},{},{}", pos.x, pos.y, pos.z)
    } else {
        format!("{},{}", pos.x, pos.z)
    };
    if candidate.starts_with(ctx.current) {
        out.push(candidate);
    }
}

fn complete_sel(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if previous(ctx) == Some("-d") {
        push_prefix(&mut out, SELECTION_SHAPES, ctx.current);
    } else if ctx.current.starts_with('-') {
        push_prefix(&mut out, SELECTOR_FLAGS, ctx.current);
    } else if ctx.arg_index == 0 {
        push_prefix(&mut out, SELECTION_SHAPES, ctx.current);
    }
    finish(out)
}

fn complete_position_1(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_position(ctx, false)
}

fn complete_position_2(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_position(ctx, false)
}

fn complete_pos(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_position(ctx, true)
}

/// Position candidates are the known player pose in comma form; selectors
/// follow `-s`.
fn complete_position(ctx: &CompletionContext<'_>, selector: bool) -> Vec<String> {
    let mut out = Vec::new();
    if selector && previous(ctx) == Some("-s") {
        push_prefix(&mut out, SELECTION_SHAPES, ctx.current);
    } else if selector && ctx.current.starts_with('-') {
        push_prefix(&mut out, &["-s"], ctx.current);
    } else if ctx.arg_index == 0 {
        push_pose(&mut out, ctx, true);
    }
    finish(out)
}

fn complete_chunk(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.current.starts_with('-') {
        push_prefix(&mut out, CHUNK_FLAGS, ctx.current);
    } else if ctx.arg_index == 0 {
        push_pose(&mut out, ctx, false);
    }
    finish(out)
}

fn complete_mask(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_masks(&mut out, ctx.current);
    }
    finish(out)
}

fn complete_distr(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    match previous(ctx) {
        Some("-m") => push_masks(&mut out, ctx.current),
        Some("-p") => {}
        _ if ctx.current.starts_with('-') => push_prefix(&mut out, DISTR_FLAGS, ctx.current),
        _ => {}
    }
    finish(out)
}
