//! Brush commands: bind a brush to the player's tool and apply it on click.

use std::collections::{BTreeMap, HashMap};

use glam::IVec3;

use crate::commands::{CommandResponse, WorldEditService};
use crate::editor::{ChunkBatch, EditJob, JobPhase};
use crate::error::{Result, WorldEditError};
use crate::model::biome::BiomeChange;
use crate::model::expression::{EvalContext, Expression};
use crate::pattern::{mask_matches, parse_block_state, parse_mask, parse_pattern};
use crate::types::{
    BiomeId, BlockChange, BlockMask, BlockPattern, ButcherFlags, CuboidSelection, HistoryEntry,
    PasteOptions, StoredBlock,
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
    Biome {
        biome: BiomeId,
    },
    Butcher {
        flags: ButcherFlags,
    },
    Deform {
        expression: String,
        raw_coords: bool,
        offset_center: bool,
    },
    Dilate {
        iterations: i32,
    },
    Erode {
        iterations: i32,
    },
    Extinguish,
    Feature {
        feature: String,
    },
    Forest {
        tree_type: String,
        density: f64,
    },
    Heightmap {
        scale: f64,
        invert: bool,
    },
    Morph {
        erode_faces: usize,
        erode_iter: i32,
        dilate_faces: usize,
        dilate_iter: i32,
    },
    Paint {
        pattern: BlockPattern,
        density: f64,
        mask: Option<BlockMask>,
    },
    Snow {
        stack: bool,
    },
    SnowSmooth {
        iterations: i32,
        snow_block_count: i32,
        mask: Option<BlockMask>,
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
            BrushKind::Biome { biome } => {
                format!("Biome brush ({}, radius {radius})", biome.as_str())
            }
            BrushKind::Butcher { .. } => format!("Butcher brush (radius {radius})"),
            BrushKind::Deform { expression, .. } => {
                format!("Deform brush (radius {radius}, expr '{expression}')")
            }
            BrushKind::Dilate { iterations } => {
                format!("Dilate brush (radius {radius}, {iterations} iteration(s))")
            }
            BrushKind::Erode { iterations } => {
                format!("Erode brush (radius {radius}, {iterations} iteration(s))")
            }
            BrushKind::Extinguish => format!("Extinguish brush (radius {radius})"),
            BrushKind::Feature { feature } => {
                format!("Feature brush ({feature}, radius {radius})")
            }
            BrushKind::Forest { tree_type, density } => {
                format!("Forest brush ({tree_type}, radius {radius}, density {density}%)")
            }
            BrushKind::Heightmap { scale, invert } => {
                let dir = if *invert { ", inverted" } else { "" };
                format!("Heightmap brush (radius {radius}, scale {scale}{dir})")
            }
            BrushKind::Morph {
                erode_faces,
                erode_iter,
                dilate_faces,
                dilate_iter,
            } => format!(
                "Morph brush (radius {radius}, erode {erode_faces}/{erode_iter}, dilate {dilate_faces}/{dilate_iter})"
            ),
            BrushKind::Paint { density, .. } => {
                format!("Paint brush (radius {radius}, density {density}%)")
            }
            BrushKind::Snow { stack } => {
                let mode = if *stack { ", stacked" } else { "" };
                format!("Snow brush (radius {radius}{mode})")
            }
            BrushKind::SnowSmooth { iterations, .. } => {
                format!("SnowSmooth brush (radius {radius}, {iterations} iteration(s))")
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
        "biome" | "b" => {
            let (biome, radius) = parse_biome_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Biome { biome },
                    radius,
                },
            )
        }
        "butcher" | "kill" => {
            let (radius, flags) = parse_butcher_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Butcher { flags },
                    radius,
                },
            )
        }
        "deform" => {
            let (radius, expression, raw_coords, offset_center) = parse_deform_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Deform {
                        expression,
                        raw_coords,
                        offset_center,
                    },
                    radius,
                },
            )
        }
        "dilate" => {
            let (radius, iterations) =
                parse_iter_brush(args, "/brush dilate [radius] [iterations]")?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Dilate { iterations },
                    radius,
                },
            )
        }
        "erode" => {
            let (radius, iterations) =
                parse_iter_brush(args, "/brush erode [radius] [iterations]")?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Erode { iterations },
                    radius,
                },
            )
        }
        "extinguish" | "ex" => {
            let radius = parse_shape_radius(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Extinguish,
                    radius,
                },
            )
        }
        "feature" => {
            let (feature, radius) = parse_feature_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Feature { feature },
                    radius,
                },
            )
        }
        "forest" => {
            let (radius, tree_type, density) = parse_forest_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Forest { tree_type, density },
                    radius,
                },
            )
        }
        "heightmap" | "height" => {
            let (radius, scale, invert) = parse_heightmap_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Heightmap { scale, invert },
                    radius,
                },
            )
        }
        "morph" => {
            let (radius, erode_faces, erode_iter, dilate_faces, dilate_iter) =
                parse_morph_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Morph {
                        erode_faces,
                        erode_iter,
                        dilate_faces,
                        dilate_iter,
                    },
                    radius,
                },
            )
        }
        "paint" => {
            let (pattern, radius, density, mask) = parse_paint_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Paint {
                        pattern,
                        density,
                        mask,
                    },
                    radius,
                },
            )
        }
        "snow" => {
            let (radius, stack) = parse_snow_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::Snow { stack },
                    radius,
                },
            )
        }
        "snowsmooth" => {
            let (radius, iterations, snow_block_count, mask) = parse_snowsmooth_brush(args)?;
            bind(
                ctx,
                BrushBinding {
                    kind: BrushKind::SnowSmooth {
                        iterations,
                        snow_block_count,
                        mask,
                    },
                    radius,
                },
            )
        }
        other => Err(WorldEditError::Usage(format!(
            "unknown brush '{other}'; use /brush <sphere|cyl|set|clipboard|apply|smooth|gravity|raise|lower|splatter|biome|butcher|deform|dilate|erode|extinguish|feature|forest|heightmap|morph|paint|snow|snowsmooth|none>"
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
        BrushKind::Biome { biome } => apply_biome_brush(ctx, center, binding.radius, biome),
        BrushKind::Butcher { flags } => {
            let killed =
                ctx.world
                    .butcher_entities(center.as_vec3(), Some(binding.radius as f32), flags)?;
            ctx.reply(format!("Killed {killed} mobs"));
            Ok(())
        }
        BrushKind::Deform {
            expression,
            raw_coords,
            offset_center,
        } => {
            let changes = deform_changes(
                ctx.world,
                center,
                binding.radius,
                expression,
                *raw_coords,
                *offset_center,
            )?;
            let job = job_from_changes("brush deform", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Dilate { iterations } => {
            let changes = morph_changes(ctx.world, center, binding.radius, 0, 0, 2, *iterations)?;
            let job = job_from_changes("brush dilate", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Erode { iterations } => {
            let changes = morph_changes(ctx.world, center, binding.radius, 3, *iterations, 0, 0)?;
            let job = job_from_changes("brush erode", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Extinguish => {
            let changes = extinguish_changes(ctx.world, center, binding.radius);
            let job = job_from_changes("brush extinguish", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Feature { feature } => {
            let changes = feature_changes(ctx.world, center, binding.radius, feature)?;
            let job = job_from_changes("brush feature", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Forest { tree_type, density } => {
            let changes = forest_changes(ctx.world, center, binding.radius, tree_type, *density)?;
            let job = job_from_changes("brush forest", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Heightmap { scale, invert } => {
            let changes = heightmap_changes(ctx.world, center, binding.radius, *scale, *invert);
            let job = job_from_changes("brush heightmap", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Morph {
            erode_faces,
            erode_iter,
            dilate_faces,
            dilate_iter,
        } => {
            let changes = morph_changes(
                ctx.world,
                center,
                binding.radius,
                *erode_faces,
                *erode_iter,
                *dilate_faces,
                *dilate_iter,
            )?;
            let job = job_from_changes("brush morph", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Paint {
            pattern,
            density,
            mask,
        } => {
            let changes = paint_changes(
                ctx.world,
                center,
                binding.radius,
                pattern,
                *density,
                mask.as_ref(),
            );
            let job = job_from_changes("brush paint", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::Snow { stack } => {
            let changes = snow_changes(ctx.world, center, binding.radius, *stack);
            let job = job_from_changes("brush snow", ctx.world.world_id(), changes);
            ctx.queue_or_run(job, true)
        }
        BrushKind::SnowSmooth {
            iterations,
            snow_block_count,
            mask,
        } => {
            let changes = snowsmooth_changes(
                ctx.world,
                center,
                binding.radius,
                *iterations,
                *snow_block_count,
                mask.as_ref(),
            );
            let job = job_from_changes("brush snowsmooth", ctx.world.world_id(), changes);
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
                "biome",
                "butcher",
                "deform",
                "dilate",
                "erode",
                "extinguish",
                "feature",
                "forest",
                "heightmap",
                "morph",
                "paint",
                "snow",
                "snowsmooth",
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

fn parse_biome_brush(args: &[String]) -> Result<(BiomeId, i32)> {
    let usage = "/brush biome <biome> [radius]";
    let mut biome = None;
    let mut radius = None;
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if biome.is_none() {
            biome = Some(BiomeId::new(arg.as_str()));
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((
        biome.ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?,
        radius.unwrap_or(DEFAULT_RADIUS),
    ))
}

fn parse_butcher_brush(args: &[String]) -> Result<(i32, ButcherFlags)> {
    let usage = "/brush butcher [radius] [-p] [-n] [-g] [-a] [-b] [-t] [-f] [-r] [-w] [-l]";
    let mut flags = ButcherFlags::default();
    let mut radius = None;
    for arg in args {
        if let Some(short) = arg.strip_prefix('-')
            && !short.is_empty()
            && !short.starts_with(|c: char| c.is_ascii_digit())
        {
            for ch in short.chars() {
                match ch {
                    'p' | 't' => flags.pets = true,
                    'n' => flags.npcs = true,
                    'g' => flags.golems = true,
                    'a' => flags.animals = true,
                    'b' => flags.ambient = true,
                    'f' => flags.friendly = true,
                    'r' => flags.all = true,
                    'w' => flags.water = true,
                    'l' => flags.lightning = true,
                    _ => return Err(WorldEditError::Usage(usage.to_owned())),
                }
            }
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((radius.unwrap_or(DEFAULT_RADIUS), flags))
}

fn parse_deform_brush(args: &[String]) -> Result<(i32, String, bool, bool)> {
    let usage = "/brush deform [radius] [-r] [-c] <expression...>";
    let mut raw_coords = false;
    let mut offset_center = false;
    let mut radius = None;
    let mut expr_tokens: Vec<&str> = Vec::new();
    for arg in args {
        if expr_tokens.is_empty()
            && let Some(short) = arg.strip_prefix('-')
            && !short.is_empty()
            && short.chars().all(|c| matches!(c, 'r' | 'c' | 'o' | 'l'))
        {
            for ch in short.chars() {
                match ch {
                    'r' => raw_coords = true,
                    'c' => offset_center = true,
                    'o' | 'l' => {}
                    _ => return Err(WorldEditError::Usage(usage.to_owned())),
                }
            }
        } else if expr_tokens.is_empty() && radius.is_none() {
            if let Ok(value) = arg.parse::<i32>()
                && value >= 1
            {
                radius = Some(value);
            } else {
                expr_tokens.push(arg.as_str());
            }
        } else {
            expr_tokens.push(arg.as_str());
        }
    }
    if expr_tokens.is_empty() {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let source = expr_tokens.join(" ");
    Expression::parse(&source).map_err(|error| WorldEditError::Parse(error.to_string()))?;
    Ok((
        radius.unwrap_or(DEFAULT_RADIUS),
        source,
        raw_coords,
        offset_center,
    ))
}

fn parse_iter_brush(args: &[String], usage: &str) -> Result<(i32, i32)> {
    let mut radius = None;
    let mut iterations = None;
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else if iterations.is_none() {
            iterations = Some(parse_positive(arg, usage)?.min(20));
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((radius.unwrap_or(DEFAULT_RADIUS), iterations.unwrap_or(1)))
}

fn parse_feature_brush(args: &[String]) -> Result<(String, i32)> {
    let usage = "/brush feature <feature> [radius]";
    let mut feature = None;
    let mut radius = None;
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if feature.is_none() {
            let normalized = arg
                .trim()
                .strip_prefix("minecraft:")
                .unwrap_or(arg.trim())
                .to_ascii_lowercase();
            if !is_supported_feature(&normalized) {
                return Err(WorldEditError::Usage(format!(
                    "unknown feature '{arg}'; usage: {usage}"
                )));
            }
            feature = Some(normalized);
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((
        feature.ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?,
        radius.unwrap_or(DEFAULT_RADIUS),
    ))
}

fn is_supported_feature(name: &str) -> bool {
    matches!(
        name,
        "oak"
            | "birch"
            | "spruce"
            | "jungle"
            | "acacia"
            | "dark_oak"
            | "cherry"
            | "mangrove"
            | "ore_diamond"
            | "ore_iron"
            | "ore_coal"
            | "ore_gold"
            | "ore_emerald"
            | "ore_copper"
            | "lake_water"
            | "lake_lava"
            | "glowstone"
            | "ice_spike"
            | "boulder"
    )
}

fn parse_forest_brush(args: &[String]) -> Result<(i32, String, f64)> {
    let usage = "/brush forest [radius] [type] [density]";
    let mut radius = None;
    let mut tree_type = None;
    let mut density = None;
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        if radius.is_none()
            && let Ok(v) = arg.parse::<i32>()
            && v >= 1
        {
            radius = Some(v);
            continue;
        }
        if tree_type.is_none() && arg.parse::<f64>().is_err() {
            super::region::tree_materials(arg)?;
            tree_type = Some(arg.to_ascii_lowercase());
            continue;
        }
        if density.is_none()
            && let Ok(v) = arg.parse::<f64>()
            && v.is_finite()
            && (0.0..=100.0).contains(&v)
        {
            density = Some(v);
            continue;
        }
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok((
        radius.unwrap_or(DEFAULT_RADIUS),
        tree_type.unwrap_or_else(|| "oak".to_owned()),
        density.unwrap_or(5.0),
    ))
}

fn parse_heightmap_brush(args: &[String]) -> Result<(i32, f64, bool)> {
    let usage = "/brush heightmap [radius] [scale] [-i]";
    let mut radius = None;
    let mut scale = None;
    let mut invert = false;
    for arg in args {
        if arg == "-i" {
            invert = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else if scale.is_none() {
            let v: f64 = arg
                .parse()
                .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
            if !v.is_finite() || v <= 0.0 {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            scale = Some(v);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((
        radius.unwrap_or(DEFAULT_RADIUS),
        scale.unwrap_or(1.0),
        invert,
    ))
}

fn parse_morph_brush(args: &[String]) -> Result<(i32, usize, i32, usize, i32)> {
    let usage = "/brush morph [radius] [erode_faces] [erode_iter] [dilate_faces] [dilate_iter]";
    if args.len() > 5 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let radius = match args.first() {
        Some(raw) => parse_positive(raw, usage)?,
        None => DEFAULT_RADIUS,
    };
    let erode_faces = match args.get(1) {
        Some(raw) => parse_positive(raw, usage)?.clamp(1, 6) as usize,
        None => 3,
    };
    let erode_iter = match args.get(2) {
        Some(raw) => parse_positive(raw, usage)?.min(20),
        None => 1,
    };
    let dilate_faces = match args.get(3) {
        Some(raw) => parse_positive(raw, usage)?.clamp(1, 6) as usize,
        None => 3,
    };
    let dilate_iter = match args.get(4) {
        Some(raw) => parse_positive(raw, usage)?.min(20),
        None => 1,
    };
    Ok((radius, erode_faces, erode_iter, dilate_faces, dilate_iter))
}

fn parse_paint_brush(args: &[String]) -> Result<(BlockPattern, i32, f64, Option<BlockMask>)> {
    let usage = "/brush paint <pattern> [radius] [density] [-m <mask>]";
    let mut pattern = None;
    let mut radius = None;
    let mut density = None;
    let mut mask = None;
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "-m" {
            idx += 1;
            let raw = args
                .get(idx)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            mask = Some(parse_mask(raw)?);
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if pattern.is_none() {
            pattern = Some(parse_pattern(arg)?);
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else if density.is_none() {
            let v: f64 = arg
                .parse()
                .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
            if !v.is_finite() || !(0.0..=100.0).contains(&v) {
                return Err(WorldEditError::Usage(usage.to_owned()));
            }
            density = Some(v);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        idx += 1;
    }
    Ok((
        pattern.ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?,
        radius.unwrap_or(DEFAULT_RADIUS),
        density.unwrap_or(100.0),
        mask,
    ))
}

fn parse_snow_brush(args: &[String]) -> Result<(i32, bool)> {
    let usage = "/brush snow [radius] [-s]";
    let mut radius = None;
    let mut stack = false;
    for arg in args {
        if arg == "-s" {
            stack = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
    }
    Ok((radius.unwrap_or(DEFAULT_RADIUS), stack))
}

fn parse_snowsmooth_brush(args: &[String]) -> Result<(i32, i32, i32, Option<BlockMask>)> {
    let usage = "/brush snowsmooth [radius] [iterations] [-l <snowBlockCount>] [-m <mask>]";
    let mut radius = None;
    let mut iterations = None;
    let mut snow_block_count = 1i32;
    let mut mask = None;
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx].as_str();
        if arg == "-l" {
            idx += 1;
            let raw = args
                .get(idx)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            snow_block_count = raw
                .parse::<i32>()
                .map_err(|_| WorldEditError::Usage(usage.to_owned()))?
                .max(0);
        } else if arg == "-m" {
            idx += 1;
            let raw = args
                .get(idx)
                .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
            mask = Some(parse_mask(raw)?);
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else if radius.is_none() {
            radius = Some(parse_positive(arg, usage)?);
        } else if iterations.is_none() {
            iterations = Some(parse_positive(arg, usage)?.min(100));
        } else {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        idx += 1;
    }
    Ok((
        radius.unwrap_or(DEFAULT_RADIUS),
        iterations.unwrap_or(1),
        snow_block_count,
        mask,
    ))
}

fn apply_biome_brush(
    ctx: &mut CommandContext<'_>,
    center: IVec3,
    radius: i32,
    biome: &BiomeId,
) -> Result<()> {
    let caps = ctx.world.capabilities();
    caps.require("biomes", caps.biomes)?;
    let world_id = ctx.world.world_id().to_owned();
    let mut changes = Vec::new();
    for y in (center.y - radius)..=(center.y + radius) {
        for z in (center.z - radius)..=(center.z + radius) {
            for x in (center.x - radius)..=(center.x + radius) {
                let pos = IVec3::new(x, y, z);
                if !in_sphere(pos, center, radius) {
                    continue;
                }
                let before = ctx.world.biome_at(pos);
                if ctx.world.set_biome(pos, biome)? {
                    changes.push(BiomeChange {
                        pos,
                        before,
                        after: biome.clone(),
                    });
                }
            }
        }
    }
    if !changes.is_empty() {
        ctx.service
            .sessions
            .history_mut(ctx.player)
            .record(HistoryEntry {
                label: "brush biome".to_owned(),
                world_id,
                changes: Vec::new(),
                entities: Vec::new(),
                biomes: changes.clone(),
            });
    }
    ctx.reply(format!("brush biome: {} cells changed", changes.len()));
    Ok(())
}

fn deform_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    source: &str,
    raw_coords: bool,
    offset_center: bool,
) -> Result<Vec<BlockChange>> {
    let expression =
        Expression::parse(source).map_err(|error| WorldEditError::Parse(error.to_string()))?;
    let mut snapshot: HashMap<IVec3, StoredBlock> = HashMap::new();
    for y in (center.y - radius)..=(center.y + radius) {
        for z in (center.z - radius)..=(center.z + radius) {
            for x in (center.x - radius)..=(center.x + radius) {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = world.stored_block(pos) {
                    snapshot.insert(pos, block);
                }
            }
        }
    }
    let half = (radius as f64).max(0.5);
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    for y in (center.y - radius)..=(center.y + radius) {
        for z in (center.z - radius)..=(center.z + radius) {
            for x in (center.x - radius)..=(center.x + radius) {
                let pos = IVec3::new(x, y, z);
                if !in_sphere(pos, center, radius) {
                    continue;
                }
                let (vx, vy, vz) = if raw_coords {
                    (x as f64, y as f64, z as f64)
                } else if offset_center {
                    (
                        (x - center.x) as f64,
                        (y - center.y) as f64,
                        (z - center.z) as f64,
                    )
                } else {
                    (
                        (x - center.x) as f64 / half,
                        (y - center.y) as f64 / half,
                        (z - center.z) as f64 / half,
                    )
                };
                let mut eval_ctx = EvalContext::new();
                eval_ctx.set_xyz(vx, vy, vz);
                expression
                    .eval(&mut eval_ctx)
                    .map_err(|error| WorldEditError::Parse(error.to_string()))?;
                let nx = eval_ctx
                    .get_variable("x")
                    .and_then(|v| v.as_number().ok())
                    .unwrap_or(vx);
                let ny = eval_ctx
                    .get_variable("y")
                    .and_then(|v| v.as_number().ok())
                    .unwrap_or(vy);
                let nz = eval_ctx
                    .get_variable("z")
                    .and_then(|v| v.as_number().ok())
                    .unwrap_or(vz);
                let sample = if raw_coords {
                    IVec3::new(nx.round() as i32, ny.round() as i32, nz.round() as i32)
                } else if offset_center {
                    IVec3::new(
                        center.x + nx.round() as i32,
                        center.y + ny.round() as i32,
                        center.z + nz.round() as i32,
                    )
                } else {
                    IVec3::new(
                        center.x + (nx * half).round() as i32,
                        center.y + (ny * half).round() as i32,
                        center.z + (nz * half).round() as i32,
                    )
                };
                let block = snapshot
                    .get(&sample)
                    .cloned()
                    .unwrap_or_else(|| StoredBlock {
                        state: "minecraft:air".to_owned(),
                        nbt: None,
                    });
                overlay.insert(pos, block);
            }
        }
    }
    Ok(diff_overlay(&overlay, world))
}

fn morph_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    erode_faces: usize,
    erode_iter: i32,
    dilate_faces: usize,
    dilate_iter: i32,
) -> Result<Vec<BlockChange>> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    let neighbors = [
        IVec3::X,
        IVec3::NEG_X,
        IVec3::Y,
        IVec3::NEG_Y,
        IVec3::Z,
        IVec3::NEG_Z,
    ];
    for _ in 0..erode_iter {
        let mut next: Vec<(IVec3, StoredBlock)> = Vec::new();
        for y in (center.y - radius)..=(center.y + radius) {
            for z in (center.z - radius)..=(center.z + radius) {
                for x in (center.x - radius)..=(center.x + radius) {
                    let pos = IVec3::new(x, y, z);
                    if !in_sphere(pos, center, radius) {
                        continue;
                    }
                    let Some(block) = read(&overlay, world, pos) else {
                        continue;
                    };
                    if is_air(Some(&block)) {
                        continue;
                    }
                    let air_count = neighbors
                        .iter()
                        .filter(|&&off| {
                            read(&overlay, world, pos + off).is_none_or(|n| is_air(Some(&n)))
                        })
                        .count();
                    if air_count >= erode_faces {
                        next.push((
                            pos,
                            StoredBlock {
                                state: "minecraft:air".to_owned(),
                                nbt: None,
                            },
                        ));
                    }
                }
            }
        }
        for (pos, block) in next {
            overlay.insert(pos, block);
        }
    }
    for _ in 0..dilate_iter {
        let mut next: Vec<(IVec3, StoredBlock)> = Vec::new();
        for y in (center.y - radius)..=(center.y + radius) {
            for z in (center.z - radius)..=(center.z + radius) {
                for x in (center.x - radius)..=(center.x + radius) {
                    let pos = IVec3::new(x, y, z);
                    if !in_sphere(pos, center, radius) {
                        continue;
                    }
                    let Some(block) = read(&overlay, world, pos) else {
                        continue;
                    };
                    if !is_air(Some(&block)) {
                        continue;
                    }
                    let mut counts: BTreeMap<String, (usize, StoredBlock)> = BTreeMap::new();
                    let mut solid_count = 0usize;
                    for &off in &neighbors {
                        if let Some(n) = read(&overlay, world, pos + off)
                            && !is_air(Some(&n))
                        {
                            solid_count += 1;
                            counts
                                .entry(n.state.clone())
                                .and_modify(|(c, _)| *c += 1)
                                .or_insert((1, n));
                        }
                    }
                    if solid_count >= dilate_faces
                        && let Some((_, (_, chosen))) =
                            counts.into_iter().max_by_key(|(_, (c, _))| *c)
                    {
                        next.push((pos, chosen));
                    }
                }
            }
        }
        for (pos, block) in next {
            overlay.insert(pos, block);
        }
    }
    Ok(diff_overlay(&overlay, world))
}

fn extinguish_changes(world: &dyn WorldEditWorld, center: IVec3, radius: i32) -> Vec<BlockChange> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    for y in (center.y - radius)..=(center.y + radius) {
        for z in (center.z - radius)..=(center.z + radius) {
            for x in (center.x - radius)..=(center.x + radius) {
                let pos = IVec3::new(x, y, z);
                if !in_sphere(pos, center, radius) {
                    continue;
                }
                let Some(block) = world.stored_block(pos) else {
                    continue;
                };
                if let Ok(parsed) = parse_block_state(&block.state)
                    && (parsed.name == "minecraft:fire" || parsed.name == "minecraft:soul_fire")
                {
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
    }
    diff_overlay(&overlay, world)
}

fn feature_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    feature: &str,
) -> Result<Vec<BlockChange>> {
    let bounds = bounds_around(world.world_id(), center, radius.max(3), radius.max(6));
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    match feature {
        "oak" | "birch" | "spruce" | "jungle" | "acacia" | "dark_oak" | "cherry" | "mangrove" => {
            let (log, leaves) = super::region::tree_materials(feature)?;
            super::region::place_tree_blocks(center, log, leaves, &bounds, &mut overlay);
        }
        "ore_diamond" | "ore_iron" | "ore_coal" | "ore_gold" | "ore_emerald" | "ore_copper" => {
            let ore = match feature {
                "ore_diamond" => "minecraft:diamond_ore",
                "ore_iron" => "minecraft:iron_ore",
                "ore_coal" => "minecraft:coal_ore",
                "ore_gold" => "minecraft:gold_ore",
                "ore_emerald" => "minecraft:emerald_ore",
                _ => "minecraft:copper_ore",
            };
            for dz in -1i32..=1 {
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        if dx.abs() + dy.abs() + dz.abs() <= 2 {
                            overlay.insert(
                                center + IVec3::new(dx, dy, dz),
                                StoredBlock {
                                    state: ore.to_owned(),
                                    nbt: None,
                                },
                            );
                        }
                    }
                }
            }
        }
        "lake_water" | "lake_lava" => {
            let fluid = if feature == "lake_lava" {
                "minecraft:lava"
            } else {
                "minecraft:water"
            };
            let r = radius.min(4);
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx * dx + dz * dz <= r * r {
                        overlay.insert(
                            center + IVec3::new(dx, 0, dz),
                            StoredBlock {
                                state: fluid.to_owned(),
                                nbt: None,
                            },
                        );
                    }
                }
            }
        }
        "glowstone" => {
            for dz in -1i32..=1 {
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        if dx.abs() + dy.abs() + dz.abs() <= 2 {
                            overlay.insert(
                                center + IVec3::new(dx, dy, dz),
                                StoredBlock {
                                    state: "minecraft:glowstone".to_owned(),
                                    nbt: None,
                                },
                            );
                        }
                    }
                }
            }
        }
        "ice_spike" => {
            for dy in 0..=radius.max(3) {
                overlay.insert(
                    center + IVec3::new(0, dy, 0),
                    StoredBlock {
                        state: "minecraft:packed_ice".to_owned(),
                        nbt: None,
                    },
                );
            }
        }
        "boulder" => {
            for dz in -1i32..=1 {
                for dy in 0i32..=1 {
                    for dx in -1i32..=1 {
                        if dx.abs() + dy.abs() + dz.abs() <= 2 {
                            overlay.insert(
                                center + IVec3::new(dx, dy, dz),
                                StoredBlock {
                                    state: "minecraft:mossy_cobblestone".to_owned(),
                                    nbt: None,
                                },
                            );
                        }
                    }
                }
            }
        }
        other => {
            return Err(WorldEditError::Usage(format!("unknown feature '{other}'")));
        }
    }
    Ok(diff_overlay(&overlay, world))
}

fn forest_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    tree_type: &str,
    density: f64,
) -> Result<Vec<BlockChange>> {
    let (log, leaves) = super::region::tree_materials(tree_type)?;
    let bounds = bounds_around(world.world_id(), center, radius + 2, radius + 8);
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    let mut trunks: Vec<(i32, i32)> = Vec::new();
    for z in (center.z - radius)..=(center.z + radius) {
        for x in (center.x - radius)..=(center.x + radius) {
            let dx = x - center.x;
            let dz = z - center.z;
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            if trunks
                .iter()
                .any(|&(tx, tz)| (tx - x).abs() <= 2 && (tz - z).abs() <= 2)
            {
                continue;
            }
            let roll = (hash_position(IVec3::new(x, center.y, z), PATTERN_SEED ^ 0xF0E6) % 10_000)
                as f64
                / 100.0;
            if roll >= density {
                continue;
            }
            let mut surface = None;
            for y in ((center.y - radius)..=(center.y + radius)).rev() {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = world.stored_block(pos)
                    && !is_air(Some(&block))
                {
                    surface = Some(y + 1);
                    break;
                }
            }
            let base_y = surface.unwrap_or(center.y);
            trunks.push((x, z));
            super::region::place_tree_blocks(
                IVec3::new(x, base_y, z),
                log,
                leaves,
                &bounds,
                &mut overlay,
            );
        }
    }
    Ok(diff_overlay(&overlay, world))
}

fn heightmap_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    scale: f64,
    invert: bool,
) -> Vec<BlockChange> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    let r_f = (radius as f64).max(1.0);
    for z in (center.z - radius)..=(center.z + radius) {
        for x in (center.x - radius)..=(center.x + radius) {
            let dx = (x - center.x) as f64;
            let dz = (z - center.z) as f64;
            let dist = (dx * dx + dz * dz).sqrt();
            if dist > r_f {
                continue;
            }
            let falloff = 0.5 * (1.0 + (std::f64::consts::PI * dist / r_f).cos());
            let delta = (scale * r_f * falloff).round() as i32;
            if delta <= 0 {
                continue;
            }
            let mut surface = None;
            for y in ((center.y - radius)..=(center.y + radius)).rev() {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = world.stored_block(pos)
                    && !is_air(Some(&block))
                {
                    surface = Some((y, block));
                    break;
                }
            }
            let Some((top_y, top_block)) = surface else {
                continue;
            };
            if invert {
                for step in 0..delta {
                    let pos = IVec3::new(x, top_y - step, z);
                    if world.stored_block(pos).is_some() {
                        overlay.insert(
                            pos,
                            StoredBlock {
                                state: "minecraft:air".to_owned(),
                                nbt: None,
                            },
                        );
                    }
                }
            } else {
                for step in 1..=delta {
                    let pos = IVec3::new(x, top_y + step, z);
                    if world.stored_block(pos).is_some() {
                        overlay.insert(pos, top_block.clone());
                    }
                }
            }
        }
    }
    diff_overlay(&overlay, world)
}

fn paint_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    pattern: &BlockPattern,
    density: f64,
    mask: Option<&BlockMask>,
) -> Vec<BlockChange> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    for z in (center.z - radius)..=(center.z + radius) {
        for x in (center.x - radius)..=(center.x + radius) {
            let dx = x - center.x;
            let dz = z - center.z;
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            let mut surface = None;
            for y in ((center.y - radius)..=(center.y + radius)).rev() {
                let pos = IVec3::new(x, y, z);
                if let Some(block) = world.stored_block(pos)
                    && !is_air(Some(&block))
                {
                    surface = Some((pos, block));
                    break;
                }
            }
            let Some((pos, block)) = surface else {
                continue;
            };
            if let Some(mask) = mask
                && parse_block_state(&block.state)
                    .map(|parsed| !mask_matches(mask, &parsed))
                    .unwrap_or(true)
            {
                continue;
            }
            let roll = (hash_position(pos, PATTERN_SEED ^ 0xA1B2) % 10_000) as f64 / 100.0;
            if roll >= density {
                continue;
            }
            if let Some(state) = pick_state(pattern, pos) {
                overlay.insert(
                    pos,
                    StoredBlock {
                        state: state.canonical(),
                        nbt: None,
                    },
                );
            }
        }
    }
    diff_overlay(&overlay, world)
}

fn snow_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    stack: bool,
) -> Vec<BlockChange> {
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    for z in (center.z - radius)..=(center.z + radius) {
        for x in (center.x - radius)..=(center.x + radius) {
            let dx = x - center.x;
            let dz = z - center.z;
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            let mut top = None;
            for y in ((center.y - radius)..=(center.y + radius)).rev() {
                let pos = IVec3::new(x, y, z);
                let Some(block) = world.stored_block(pos) else {
                    continue;
                };
                if is_air(Some(&block)) {
                    continue;
                }
                top = Some((pos, block));
                break;
            }
            let Some((pos, block)) = top else {
                continue;
            };
            let Ok(parsed) = parse_block_state(&block.state) else {
                continue;
            };
            if parsed.name == "minecraft:water" || parsed.name == "minecraft:flowing_water" {
                overlay.insert(
                    pos,
                    StoredBlock {
                        state: "minecraft:ice".to_owned(),
                        nbt: None,
                    },
                );
                continue;
            }
            if parsed.name == "minecraft:snow" {
                if !stack {
                    continue;
                }
                let layers = parsed
                    .properties
                    .get("layers")
                    .and_then(|v| v.parse::<i32>().ok())
                    .unwrap_or(1);
                let next_state = if layers >= 8 {
                    "minecraft:snow_block".to_owned()
                } else {
                    format!("minecraft:snow[layers={}]", layers + 1)
                };
                overlay.insert(
                    pos,
                    StoredBlock {
                        state: next_state,
                        nbt: None,
                    },
                );
                continue;
            }
            let above = pos + IVec3::Y;
            if world
                .stored_block(above)
                .is_some_and(|cell| is_air(Some(&cell)))
            {
                overlay.insert(
                    above,
                    StoredBlock {
                        state: "minecraft:snow[layers=1]".to_owned(),
                        nbt: None,
                    },
                );
            }
        }
    }
    diff_overlay(&overlay, world)
}

fn snow_layer_count(block: &StoredBlock) -> Option<i32> {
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

fn snowsmooth_changes(
    world: &dyn WorldEditWorld,
    center: IVec3,
    radius: i32,
    iterations: i32,
    _snow_block_count: i32,
    mask: Option<&BlockMask>,
) -> Vec<BlockChange> {
    let mut heights: HashMap<(i32, i32), f64> = HashMap::new();
    let mut base_y: HashMap<(i32, i32), i32> = HashMap::new();
    for z in (center.z - radius)..=(center.z + radius) {
        for x in (center.x - radius)..=(center.x + radius) {
            let dx = x - center.x;
            let dz = z - center.z;
            if dx * dx + dz * dz > radius * radius {
                continue;
            }
            for y in ((center.y - radius)..=(center.y + radius)).rev() {
                let pos = IVec3::new(x, y, z);
                let Some(block) = world.stored_block(pos) else {
                    continue;
                };
                if is_air(Some(&block)) {
                    continue;
                }
                if let Some(mask) = mask
                    && parse_block_state(&block.state)
                        .map(|parsed| !mask_matches(mask, &parsed))
                        .unwrap_or(true)
                {
                    break;
                }
                if let Some(layers) = snow_layer_count(&block) {
                    heights.insert((x, z), (y as f64) + (layers as f64) / 8.0);
                    base_y.insert((x, z), y);
                } else {
                    heights.insert((x, z), (y + 1) as f64);
                    base_y.insert((x, z), y + 1);
                }
                break;
            }
        }
    }
    for _ in 0..iterations {
        let mut next = heights.clone();
        for (&(x, z), &current) in &heights {
            let mut sum = current;
            let mut count = 1.0;
            for dz in -1i32..=1 {
                for dx in -1i32..=1 {
                    if dx == 0 && dz == 0 {
                        continue;
                    }
                    if let Some(&neighbor) = heights.get(&(x + dx, z + dz)) {
                        sum += neighbor;
                        count += 1.0;
                    }
                }
            }
            next.insert((x, z), sum / count);
        }
        heights = next;
    }
    let mut overlay: HashMap<IVec3, StoredBlock> = HashMap::new();
    for (&(x, z), &h) in &heights {
        let Some(&orig_y) = base_y.get(&(x, z)) else {
            continue;
        };
        let total_layers = ((h - orig_y as f64) * 8.0).round() as i32;
        if total_layers <= 0 {
            let pos = IVec3::new(x, orig_y, z);
            if world
                .stored_block(pos)
                .is_some_and(|b| snow_layer_count(&b).is_some())
            {
                overlay.insert(
                    pos,
                    StoredBlock {
                        state: "minecraft:air".to_owned(),
                        nbt: None,
                    },
                );
            }
        } else {
            let clamped = total_layers.clamp(1, 8);
            let pos = IVec3::new(x, orig_y, z);
            if world.stored_block(pos).is_some() {
                overlay.insert(
                    pos,
                    StoredBlock {
                        state: format!("minecraft:snow[layers={clamped}]"),
                        nbt: None,
                    },
                );
            }
        }
    }
    diff_overlay(&overlay, world)
}
