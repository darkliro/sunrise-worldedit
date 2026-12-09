//! Brush commands: bind a brush to the player's tool and apply it on click.

use std::collections::{BTreeMap, HashMap};

use glam::IVec3;

use crate::commands::{CommandResponse, WorldEditService};
use crate::editor::{ChunkBatch, EditJob, JobPhase};
use crate::error::{Result, WorldEditError};
use crate::pattern::{mask_matches, parse_block_state, parse_mask, parse_pattern};
use crate::types::{
    BlockChange, BlockMask, BlockPattern, CuboidSelection, HistoryEntry, PasteOptions, StoredBlock,
};
use crate::world::{MessageSink, WorldEditWorld, chunk_of};

use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "/brush",
    &["/br", "//brush", "//br"],
    &["/brush sphere <pattern> [radius] [-h]", "/brush none"],
    "sunrise.worldedit.brush",
    brush,
)
.with_completion(complete_brush)];

/// The default radius when a brush does not name one.
const DEFAULT_RADIUS: i32 = 5;
/// Pattern seed, shared with the engine's deterministic rolls.
const PATTERN_SEED: u64 = 0x5DEE_CE66_D1CE_4E5B;

/// A brush bound to one player.
#[derive(Clone, Debug)]
pub struct BrushBinding {
    pub kind: BrushKind,
    pub radius: i32,
}

/// The operations a bound brush can perform at a clicked position.
#[derive(Clone, Debug)]
pub enum BrushKind {
    Set {
        pattern: BlockPattern,
        hollow: bool,
    },
    Sphere {
        pattern: BlockPattern,
        hollow: bool,
    },
    Cylinder {
        pattern: BlockPattern,
        height: i32,
        hollow: bool,
    },
    Clipboard {
        options: PasteOptions,
    },
    Smooth {
        iterations: i32,
        mask: Option<BlockMask>,
    },
    Gravity {
        height: i32,
    },
    Raise,
    Lower,
    Splatter {
        pattern: BlockPattern,
        decay: f64,
    },
}

impl BrushBinding {
    fn describe(&self) -> String {
        let radius = self.radius;
        match &self.kind {
            BrushKind::Set { hollow, .. } => {
                format!("Set brush (radius {radius}{})", hollow_suffix(*hollow))
            }
            BrushKind::Sphere { hollow, .. } => {
                format!("Sphere brush (radius {radius}{})", hollow_suffix(*hollow))
            }
            BrushKind::Cylinder { height, hollow, .. } => format!(
                "Cylinder brush (radius {radius}, height {height}{})",
                hollow_suffix(*hollow)
            ),
            BrushKind::Clipboard { .. } => "Clipboard brush".to_owned(),
            BrushKind::Smooth { iterations, .. } => {
                format!("Smooth brush (radius {radius}, {iterations} iteration(s))")
            }
            BrushKind::Gravity { height } => {
                format!("Gravity brush (radius {radius}, height {height})")
            }
            BrushKind::Raise => format!("Raise brush (radius {radius})"),
            BrushKind::Lower => format!("Lower brush (radius {radius})"),
            BrushKind::Splatter { decay, .. } => {
                format!("Splatter brush (radius {radius}, decay {decay})")
            }
        }
    }
}

fn hollow_suffix(hollow: bool) -> &'static str {
    if hollow { ", hollow" } else { "" }
}

fn brush(ctx: &mut CommandContext<'_>) -> Result<()> {
    let Some(subcommand) = ctx.args.first().map(|arg| arg.to_ascii_lowercase()) else {
        return match ctx.service.brushes.get(ctx.player) {
            Some(binding) => {
                ctx.reply(format!("Current brush: {}", binding.describe()));
                Ok(())
            }
            None => Err(WorldEditError::Usage(
                "/brush <sphere|cyl|set|clipboard|smooth|gravity|raise|lower|splatter|none>"
                    .to_owned(),
            )),
        };
    };
    let args = ctx.args.get(1..).unwrap_or(&[]);
    match subcommand.as_str() {
        "none" | "unbind" => {
            ctx.service.brushes.remove(ctx.player);
            ctx.reply("Brush unbound");
            Ok(())
        }
        "sphere" | "s" => {
            let (pattern, radius, hollow) = parse_pattern_radius(args, true)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Sphere { pattern, hollow },
                    radius,
                },
            )
        }
        "cyl" | "c" | "cylinder" => {
            let (pattern, height, radius, hollow) = parse_cylinder(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Cylinder {
                        pattern,
                        height,
                        hollow,
                    },
                    radius,
                },
            )
        }
        "set" => {
            let (pattern, radius, hollow) = parse_pattern_radius(args, true)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Set { pattern, hollow },
                    radius,
                },
            )
        }
        "clipboard" | "copy" => {
            let options = parse_clipboard_options(args)?;
            bind_clipboard(ctx, options)
        }
        "apply" | "paste" => {
            let options = parse_apply_options(args)?;
            bind_clipboard(ctx, options)
        }
        "smooth" => {
            let (radius, iterations, mask) = parse_smooth(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Smooth { iterations, mask },
                    radius,
                },
            )
        }
        "gravity" | "grav" => {
            let (radius, height) = parse_gravity(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Gravity { height },
                    radius,
                },
            )
        }
        "raise" => {
            let radius = parse_shape_radius(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Raise,
                    radius,
                },
            )
        }
        "lower" => {
            let radius = parse_shape_radius(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Lower,
                    radius,
                },
            )
        }
        "splatter" | "splat" => {
            let (pattern, radius, decay) = parse_splatter(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Splatter { pattern, decay },
                    radius,
                },
            )
        }
        other => Err(WorldEditError::Usage(format!(
            "unknown brush '{other}'; use /brush <sphere|cyl|set|clipboard|smooth|gravity|raise|lower|splatter|none>"
        ))),
    }
}

fn bind(ctx: &mut CommandContext<'_>, binding: BrushBinding) -> Result<()> {
    let description = binding.describe();
    ctx.service.brushes.insert(ctx.player.to_owned(), binding);
    ctx.reply(format!("{description} bound"));
    Ok(())
}

fn bind_clipboard(ctx: &mut CommandContext<'_>, options: PasteOptions) -> Result<()> {
    if ctx.service.sessions.clipboard(ctx.player).is_none() {
        return Err(WorldEditError::NoClipboard);
    }
    bind(
        ctx,
        BrushBinding {
            kind: BrushKind::Clipboard { options },
            radius: DEFAULT_RADIUS,
        },
    )
}

fn parse_pattern_radius(args: &[String], allow_hollow: bool) -> Result<(BlockPattern, i32, bool)> {
    let usage = "/brush sphere <pattern> [radius] [-h]";
    let mut pattern = None;
    let mut radius = None;
    let mut hollow = false;
    for arg in args {
        if arg == "-h" && allow_hollow {
            hollow = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if pattern.is_none() {
            pattern = Some(parse_pattern(arg)?);
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((
        pattern.ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?,
        radius.unwrap_or(DEFAULT_RADIUS),
        hollow,
    ))
}

fn parse_cylinder(args: &[String]) -> Result<(BlockPattern, i32, i32, bool)> {
    let usage = "/brush cylinder <pattern> [radius] [height] [-h]";
    let mut pattern = None;
    let mut radius = None;
    let mut height = None;
    let mut hollow = false;
    for arg in args {
        if arg == "-h" {
            hollow = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if pattern.is_none() {
            pattern = Some(parse_pattern(arg)?);
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else if height.is_none() {
            height = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    let height = height.unwrap_or(1);
    if height < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok((
        pattern.ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?,
        height,
        radius.unwrap_or(DEFAULT_RADIUS),
        hollow,
    ))
}

fn parse_clipboard_options(args: &[String]) -> Result<PasteOptions> {
    let usage = "/brush clipboard [-a] [-v] [-o] [-e] [-b] [-m <mask>]";
    let mut options = PasteOptions::default();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "-a" => options.ignore_air = true,
            "-v" => options.skip_structure_void = false,
            "-o" => options.at_origin = true,
            "-e" => options.entities = true,
            "-b" => options.biomes = true,
            "-m" => {
                index += 1;
                let mask = args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                options.source_mask = Some(parse_mask(mask)?);
            }
            other => {
                return Err(WorldEditError::Usage(format!(
                    "unknown /brush clipboard argument '{other}'; usage: {usage}"
                )));
            }
        }
        index += 1;
    }
    Ok(options)
}

/// `/brush apply` accepts the documented shape and radius before the same
/// paste flags; the clipboard itself defines the pasted extent.
fn parse_apply_options(args: &[String]) -> Result<PasteOptions> {
    let mut flags = Vec::new();
    let mut seen_shape = false;
    let mut seen_radius = false;
    for arg in args {
        if !arg.starts_with('-') && !seen_shape {
            seen_shape = true;
            continue;
        }
        if !arg.starts_with('-') && !seen_radius && arg.parse::<i32>().is_ok() {
            seen_radius = true;
            continue;
        }
        flags.push(arg.clone());
    }
    parse_clipboard_options(&flags)
}

fn parse_smooth(args: &[String]) -> Result<(i32, i32, Option<BlockMask>)> {
    let usage = "/brush smooth [radius] [iterations] [mask]";
    let mut radius = None;
    let mut iterations = None;
    let mut mask = None;
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else if iterations.is_none() {
            iterations = Some(parse_positive(arg, usage)?);
        } else if mask.is_none() {
            mask = Some(parse_mask(arg)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((
        radius.unwrap_or(DEFAULT_RADIUS),
        iterations.unwrap_or(1),
        mask,
    ))
}

fn parse_gravity(args: &[String]) -> Result<(i32, i32)> {
    let usage = "/brush gravity [radius] [-h <height>]";
    let mut radius = None;
    let mut height = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "-h" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            height = Some(parse_positive(value, usage)?);
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        index += 1;
    }
    Ok((radius.unwrap_or(DEFAULT_RADIUS), height.unwrap_or(32)))
}

fn parse_shape_radius(args: &[String]) -> Result<i32> {
    let usage = "/brush <raise|lower> [shape] [radius]";
    let mut radius = None;
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        if matches!(
            arg.to_ascii_lowercase().as_str(),
            "sphere" | "cyl" | "cylinder"
        ) && radius.is_none()
        {
            continue;
        }
        if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok(radius.unwrap_or(DEFAULT_RADIUS))
}

fn parse_splatter(args: &[String]) -> Result<(BlockPattern, i32, f64)> {
    let usage = "/brush splatter <pattern> [radius] [decay]";
    let mut pattern = None;
    let mut radius = None;
    let mut decay = None;
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if pattern.is_none() {
            pattern = Some(parse_pattern(arg)?);
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else if decay.is_none() {
            let value: f64 = arg
                .parse()
                .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
            if !(0.0..=1.0).contains(&value) {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            decay = Some(value);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((
        pattern.ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?,
        radius.unwrap_or(DEFAULT_RADIUS),
        decay.unwrap_or(0.5),
    ))
}

fn parse_positive(raw: &str, usage: &str) -> Result<i32> {
    let value: i32 = raw
        .parse()
        .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
    if value < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok(value)
}

/// Apply the player's bound brush at `center`, the entry point a host calls on
/// a tool click.
pub fn apply_bound(
    service: &mut WorldEditService,
    world: &mut dyn WorldEditWorld,
    out: &mut dyn MessageSink,
    player: &str,
    center: IVec3,
) -> Result<CommandResponse> {
    let binding = service
        .brushes
        .get(player)
        .cloned()
        .ok_or_else(|| WorldEditError::Usage("No brush bound; use /brush".to_owned()))?;
    let args: Vec<String> = Vec::new();
    let mut response = CommandResponse::default();
    let mut ctx = CommandContext {
        player,
        args: &args,
        service,
        world,
        out,
        response: &mut response,
    };
    apply(&mut ctx, &binding, center)?;
    Ok(response)
}

fn apply(ctx: &mut CommandContext<'_>, binding: &BrushBinding, center: IVec3) -> Result<()> {
    match &binding.kind {
        BrushKind::Set { pattern, hollow } => {
            let filter = sphere_filter(center, binding.radius, *hollow);
            let bounds =
                bounds_around(ctx.world.world_id(), center, binding.radius, binding.radius);
            let job = ctx.service.engine.fill_where(
                ctx.world,
                &bounds,
                pattern,
                "brush set",
                move |pos, _| Ok(filter(pos)),
            )?;
            ctx.queue_or_run(job, true)
        }
        BrushKind::Sphere { pattern, hollow } => {
            let filter = sphere_filter(center, binding.radius, *hollow);
            let bounds =
                bounds_around(ctx.world.world_id(), center, binding.radius, binding.radius);
            let job = ctx.service.engine.fill_where(
                ctx.world,
                &bounds,
                pattern,
                "brush sphere",
                move |pos, before| Ok(is_air(before) && filter(pos)),
            )?;
            ctx.queue_or_run(job, true)
        }
        BrushKind::Cylinder {
            pattern,
            height,
            hollow,
        } => {
            let filter = cylinder_filter(center, binding.radius, *height, *hollow);
            let bounds = bounds_around(ctx.world.world_id(), center, binding.radius, *height);
            let job = ctx.service.engine.fill_where(
                ctx.world,
                &bounds,
                pattern,
                "brush cylinder",
                move |pos, before| Ok(is_air(before) && filter(pos)),
            )?;
            ctx.queue_or_run(job, true)
        }
        BrushKind::Clipboard { options } => {
            let clipboard = ctx
                .service
                .sessions
                .clipboard(ctx.player)
                .cloned()
                .ok_or(WorldEditError::NoClipboard)?;
            let (job, _) = ctx.service.engine.paste_with_selection(
                ctx.world,
                &clipboard,
                center,
                options.clone(),
                "brush clipboard",
            )?;
            ctx.queue_or_run(job, true)
        }
        BrushKind::Smooth { iterations, mask } => {
            let changes = smooth_changes(
                ctx.world,
                center,
                binding.radius,
                *iterations,
                mask.as_ref(),
            )?;
            let job = job_from_changes("brush smooth", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Gravity { height } => {
            let changes = gravity_changes(ctx.world, center, binding.radius, *height)?;
            let job = job_from_changes("brush gravity", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Raise => {
            let changes = surface_changes(ctx.world, center, binding.radius, true)?;
            let job = job_from_changes("brush raise", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Lower => {
            let changes = surface_changes(ctx.world, center, binding.radius, false)?;
            let job = job_from_changes("brush lower", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Splatter { pattern, decay } => {
            let changes = splatter_changes(ctx.world, center, binding.radius, pattern, *decay)?;
            let job = job_from_changes("brush splatter", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
    }
}

fn bounds_around(world_id: &str, center: IVec3, radius: i32, height: i32) -> CuboidSelection {
    CuboidSelection::new(
        world_id,
        IVec3::new(center.x - radius, center.y - height, center.z - radius),
        IVec3::new(center.x + radius, center.y + height, center.z + radius),
    )
    .normalized()
}

fn sphere_filter(center: IVec3, radius: i32, hollow: bool) -> impl Fn(IVec3) -> bool {
    let limit = radius * radius;
    let inner = (radius - 1).max(0) * (radius - 1).max(0);
    move |pos| {
        let offset = pos - center;
        let distance = offset.x * offset.x + offset.y * offset.y + offset.z * offset.z;
        distance <= limit && (!hollow || distance > inner)
    }
}

fn cylinder_filter(
    center: IVec3,
    radius: i32,
    height: i32,
    hollow: bool,
) -> impl Fn(IVec3) -> bool {
    let limit = radius * radius;
    let inner = (radius - 1).max(0) * (radius - 1).max(0);
    move |pos| {
        let dx = pos.x - center.x;
        let dz = pos.z - center.z;
        let horizontal = dx * dx + dz * dz;
        let vertical = pos.y >= center.y && pos.y < center.y + height;
        vertical && horizontal <= limit && (!hollow || horizontal > inner)
    }
}

fn is_air(before: Option<&StoredBlock>) -> bool {
    before
        .and_then(|block| parse_block_state(&block.state).ok())
        .is_none_or(|state| state.is_air())
}

fn local_name(state: &str) -> &str {
    let name = state.split('[').next().unwrap_or(state).trim();
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn affected_by_gravity(state: &str) -> bool {
    matches!(
        local_name(state),
        "sand"
            | "red_sand"
            | "gravel"
            | "anvil"
            | "chipped_anvil"
            | "damaged_anvil"
            | "concrete_powder"
            | "dragon_egg"
            | "suspicious_sand"
            | "suspicious_gravel"
    )
}

fn smooth_changes(
    world: &mut dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    iterations: i32,
    mask: Option<&BlockMask>,
) -> Result<Vec<BlockChange>> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    let bounds = bounds_around(world.world_id(), center, radius, radius);
    for _ in 0..iterations {
        let snapshot: Vec<(IVec3, StoredBlock)> = bounds
            .iter()
            .filter(|&pos| in_sphere(pos, center, radius))
            .filter_map(|pos| read(&overlay, world, pos).map(|block| (pos, block)))
            .collect();
        for (pos, before) in snapshot {
            let parsed = match parse_block_state(&before.state) {
                Ok(parsed) => parsed,
                Err(_) => continue,
            };
            if parsed.is_air() {
                continue;
            }
            if let Some(mask) = mask
                && !mask_matches(mask, &parsed)
            {
                continue;
            }
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for offset in NEIGHBOURS {
                if let Some(neighbour) = read(&overlay, world, pos + offset) {
                    *counts.entry(neighbour.state).or_default() += 1;
                }
            }
            let mode = counts
                .into_iter()
                .max_by_key(|(_, count)| *count)
                .map(|(state, _)| state);
            let Some(mode) = mode else { continue };
            if mode == before.state {
                continue;
            }
            let after = StoredBlock {
                state: mode,
                nbt: None,
            };
            overlay.insert(pos, after);
        }
    }
    let mut overlay: Vec<(IVec3, StoredBlock)> = overlay.into_iter().collect();
    overlay.sort_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    Ok(overlay
        .into_iter()
        .filter_map(|(pos, after)| {
            let before = world.stored_block(pos)?;
            (before != after).then_some(BlockChange {
                pos,
                before: Some(before),
                after: Some(after),
            })
        })
        .collect())
}

const NEIGHBOURS: [IVec3; 6] = [
    IVec3::new(1, 0, 0),
    IVec3::new(-1, 0, 0),
    IVec3::new(0, 1, 0),
    IVec3::new(0, -1, 0),
    IVec3::new(0, 0, 1),
    IVec3::new(0, 0, -1),
];

fn gravity_changes(
    world: &mut dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    height: i32,
) -> Result<Vec<BlockChange>> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    let floor_y = center.y - height;
    for z in center.z - radius..=center.z + radius {
        for x in center.x - radius..=center.x + radius {
            if (x - center.x).pow(2) + (z - center.z).pow(2) > radius * radius {
                continue;
            }
            for y in (floor_y..=center.y + radius).rev() {
                let pos = IVec3::new(x, y, z);
                let Some(block) = read(&overlay, world, pos) else {
                    continue;
                };
                if !affected_by_gravity(&block.state) {
                    continue;
                }
                let mut target = pos;
                while target.y > floor_y {
                    let below = target - IVec3::Y;
                    match read(&overlay, world, below) {
                        Some(below) if !is_air(Some(&below)) => break,
                        _ => target = below,
                    }
                }
                if target != pos {
                    overlay.insert(
                        pos,
                        StoredBlock {
                            state: "minecraft:air".to_owned(),
                            nbt: None,
                        },
                    );
                    overlay.insert(target, block);
                }
            }
        }
    }
    Ok(diff_overlay(&overlay, world))
}

fn surface_changes(
    world: &mut dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    raise: bool,
) -> Result<Vec<BlockChange>> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    for z in center.z - radius..=center.z + radius {
        for x in center.x - radius..=center.x + radius {
            if (x - center.x).pow(2) + (z - center.z).pow(2) > radius * radius {
                continue;
            }
            let mut surface = None;
            for y in (center.y - radius..=center.y + radius).rev() {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = read(&overlay, world, pos)
                    && !is_air(Some(&block))
                {
                    surface = Some((pos, block));
                    break;
                }
            }
            let Some((pos, block)) = surface else {
                continue;
            };
            if raise {
                let target = pos + IVec3::Y;
                if read(&overlay, world, target).is_some_and(|cell| is_air(Some(&cell))) {
                    overlay.insert(target, block);
                }
            } else {
                overlay.insert(
                    pos,
                    StoredBlock {
                        state: "minecraft:air".to_owned(),
                        nbt: None,
                    },
                );
            }
        }
    }
    Ok(diff_overlay(&overlay, world))
}

fn splatter_changes(
    world: &mut dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    pattern: &BlockPattern,
    decay: f64,
) -> Result<Vec<BlockChange>> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    for z in center.z - radius..=center.z + radius {
        for x in center.x - radius..=center.x + radius {
            let distance = ((x - center.x).pow(2) + (z - center.z).pow(2)) as f64;
            if distance > (radius * radius) as f64 {
                continue;
            }
            let mut surface = None;
            for y in (center.y - radius..=center.y + radius).rev() {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = read(&overlay, world, pos)
                    && !is_air(Some(&block))
                {
                    surface = Some(pos);
                    break;
                }
            }
            let Some(surface) = surface else { continue };
            let target = surface + IVec3::Y;
            if !read(&overlay, world, target).is_some_and(|cell| is_air(Some(&cell))) {
                continue;
            }
            let chance = decay.powf(distance.sqrt());
            if position_roll(target) as f64 / 100.0 > chance {
                continue;
            }
            let Some(state) = pick_state(pattern, target) else {
                continue;
            };
            overlay.insert(
                target,
                StoredBlock {
                    state: state.canonical(),
                    nbt: None,
                },
            );
        }
    }
    Ok(diff_overlay(&overlay, world))
}

fn diff_overlay(
    overlay: &HashMap<IVec3, StoredBlock>,
    world: &dyn WorldEditWorld,
) -> Vec<BlockChange> {
    let mut cells: Vec<(&IVec3, &StoredBlock)> = overlay.iter().collect();
    cells.sort_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
    cells
        .into_iter()
        .filter_map(|(pos, after)| {
            let before = world.stored_block(*pos)?;
            (before != *after).then_some(BlockChange {
                pos: *pos,
                before: Some(before),
                after: Some(after.clone()),
            })
        })
        .collect()
}

fn read(
    overlay: &HashMap<IVec3, StoredBlock>,
    world: &dyn WorldEditWorld,
    pos: IVec3,
) -> Option<StoredBlock> {
    overlay
        .get(&pos)
        .cloned()
        .or_else(|| world.stored_block(pos))
}

fn in_sphere(pos: IVec3, center: IVec3, radius: i32) -> bool {
    let offset = pos - center;
    offset.x * offset.x + offset.y * offset.y + offset.z * offset.z <= radius * radius
}

fn hash_position(pos: IVec3, seed: u64) -> u64 {
    let mut hash = seed;
    for value in [pos.x as i64, pos.y as i64, pos.z as i64] {
        let mut mixed = (value as u64).wrapping_add(0x9E37_79B9_7F4A_7C15) ^ hash;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        hash ^= mixed ^ (mixed >> 31);
    }
    hash
}

fn position_roll(pos: IVec3) -> u8 {
    (hash_position(pos, PATTERN_SEED) % 100) as u8
}

fn pick_state(pattern: &BlockPattern, pos: IVec3) -> Option<&crate::types::ParsedState> {
    pattern.pick_roll(hash_position(pos, PATTERN_SEED) as u32)
}

fn job_from_changes(label: &str, world_id: &str, changes: Vec<BlockChange>) -> EditJob {
    let changes: Vec<BlockChange> = changes
        .into_iter()
        .filter(|change| change.before != change.after)
        .collect();
    let mut groups: BTreeMap<(i32, i32), Vec<BlockChange>> = BTreeMap::new();
    for change in &changes {
        groups
            .entry(chunk_of(change.pos))
            .or_default()
            .push(change.clone());
    }
    let mut batches = std::collections::VecDeque::new();
    for (chunk, mut chunk_changes) in groups {
        chunk_changes.sort_by_key(|change| (change.pos.x, change.pos.y, change.pos.z));
        batches.push_back(ChunkBatch {
            chunk,
            changes: chunk_changes,
        });
    }
    let done = batches.is_empty();
    EditJob {
        history: HistoryEntry {
            label: label.to_owned(),
            world_id: world_id.to_owned(),
            changes,
            entities: Vec::new(),
            biomes: Vec::new(),
        },
        applied: 0,
        batches,
        done,
        phase: JobPhase::Ready,
        error: None,
        pre_entity_removals: Vec::new(),
        post_entity_spawns: Vec::new(),
        post_biomes: None,
    }
}

fn complete_brush(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(
            &mut out,
            &[
                "sphere",
                "cyl",
                "set",
                "clipboard",
                "apply",
                "smooth",
                "gravity",
                "raise",
                "lower",
                "splatter",
                "none",
            ],
            ctx.current,
        );
    }
    super::completion::finish(out)
}

fn push_prefix(out: &mut Vec<String>, candidates: &[&str], current: &str) {
    for candidate in candidates {
        if candidate.starts_with(current) {
            out.push((*candidate).to_owned());
        }
    }
}
