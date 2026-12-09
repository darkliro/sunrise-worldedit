//! Generation commands: shapes and expression fills around the caller.

use glam::{IVec3, Vec3};

use crate::error::{Result, WorldEditError};
use crate::model::expression::{EvalContext, Expression};
use crate::pattern::parse_pattern;
use crate::types::{BlockPattern, CuboidSelection};

use super::args::parse_i32;
use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;
use crate::editor::EditJob;

const SPHERE_USAGE: &str = "//sphere [-hr] <pattern> <radii>";
const HSPHERE_USAGE: &str = "//hsphere [-r] <pattern> <radii>";
const CYL_USAGE: &str = "//cyl [-h] <pattern> <radii> [height]";
const HCYL_USAGE: &str = "//hcyl <pattern> <radii> [height]";
const CONE_USAGE: &str = "//cone [-h] <pattern> <radii> [height] [thickness]";
const PYRAMID_USAGE: &str = "//pyramid [-h] <pattern> <size>";
const HPYRAMID_USAGE: &str = "//hpyramid <pattern> <size>";
const GENERATE_USAGE: &str = "//generate [-chor] <pattern> <expression...>";
const GENERATE_BIOME_USAGE: &str = "//generatebiome [-chor] <target> <expression...>";

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//sphere",
        &["/sphere"],
        &[SPHERE_USAGE],
        "sunrise.worldedit.generation.sphere",
        sphere,
    )
    .with_completion(complete_sphere),
    CommandSpec::new(
        "//hsphere",
        &["/hsphere"],
        &[HSPHERE_USAGE],
        "sunrise.worldedit.generation.sphere",
        hsphere,
    )
    .with_completion(complete_hsphere),
    CommandSpec::new(
        "//cyl",
        &["/cyl"],
        &[CYL_USAGE],
        "sunrise.worldedit.generation.cylinder",
        cylinder,
    )
    .with_completion(complete_cylinder),
    CommandSpec::new(
        "//hcyl",
        &["/hcyl"],
        &[HCYL_USAGE],
        "sunrise.worldedit.generation.cylinder",
        hcylinder,
    )
    .with_completion(complete_hcylinder),
    CommandSpec::new(
        "//cone",
        &["/cone"],
        &[CONE_USAGE],
        "sunrise.worldedit.generation.cone",
        cone,
    )
    .with_completion(complete_cone),
    CommandSpec::new(
        "//pyramid",
        &["/pyramid"],
        &[PYRAMID_USAGE],
        "sunrise.worldedit.generation.pyramid",
        pyramid,
    )
    .with_completion(complete_pyramid),
    CommandSpec::new(
        "//hpyramid",
        &["/hpyramid"],
        &[HPYRAMID_USAGE],
        "sunrise.worldedit.generation.pyramid",
        hpyramid,
    )
    .with_completion(complete_hpyramid),
    CommandSpec::new(
        "//generate",
        &["/generate", "//gen", "/gen", "//g", "/g"],
        &[GENERATE_USAGE],
        "sunrise.worldedit.generation.shape",
        generate,
    )
    .with_completion(complete_generate),
    CommandSpec::new(
        "//generatebiome",
        &["/generatebiome", "//genbiome", "/genbiome", "//gb", "/gb"],
        &[GENERATE_BIOME_USAGE],
        "sunrise.worldedit.generation.shape.biome",
        generate_biome,
    )
    .with_completion(complete_generate),
];

/// Split combined flags (`-hr`) from positional arguments.
fn split_flags<'a>(
    args: &'a [String],
    allowed: &str,
    usage: &str,
) -> Result<(Vec<char>, Vec<&'a str>)> {
    let mut flags = Vec::new();
    let mut positional = Vec::new();
    for arg in args {
        let is_flag = arg.len() > 1
            && arg.starts_with('-')
            && arg[1..].chars().all(|ch| ch.is_ascii_alphabetic());
        if is_flag {
            for ch in arg[1..].chars().map(|ch| ch.to_ascii_lowercase()) {
                if !allowed.contains(ch) {
                    return Err(WorldEditError::Usage(usage.to_owned()));
                }
                flags.push(ch);
            }
        } else {
            positional.push(arg.as_str());
        }
    }
    Ok((flags, positional))
}

fn placement(ctx: &CommandContext<'_>, usage: &str) -> Result<IVec3> {
    ctx.service.position(ctx.player).ok_or_else(|| {
        WorldEditError::Usage(format!(
            "{usage} needs a known player position; pass coordinates or set the player pose"
        ))
    })
}

/// Parse `a`, `a,b` or `a,b,c` radii. The documented order is N/S, U/D, E/W.
fn parse_radii(raw: &str, usage: &str) -> Result<Vec<f64>> {
    let mut radii = Vec::new();
    for part in raw.split(',') {
        let value = part
            .parse::<f64>()
            .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
        if !value.is_finite() || value <= 0.0 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        radii.push(value);
    }
    if radii.is_empty() || radii.len() > 3 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok(radii)
}

fn sphere_radii(radii: &[f64]) -> (f64, f64, f64) {
    match radii {
        [radius] => (*radius, *radius, *radius),
        [north_south, up_down] => (*north_south, *up_down, *north_south),
        [north_south, up_down, east_west] => (*north_south, *up_down, *east_west),
        _ => unreachable!("parse_radii limits the list to three values"),
    }
}

fn cylinder_radii(radii: &[f64]) -> (f64, f64) {
    match radii {
        [radius] => (*radius, *radius),
        [north_south, east_west] | [north_south, east_west, _] => (*north_south, *east_west),
        _ => unreachable!("parse_radii always returns at least one value"),
    }
}

fn bounds(center: IVec3, rx: f64, ry: f64, rz: f64) -> CuboidSelection {
    let min = IVec3::new(
        (center.x as f64 - rx).floor() as i32,
        (center.y as f64 - ry).floor() as i32,
        (center.z as f64 - rz).floor() as i32,
    );
    let max = IVec3::new(
        (center.x as f64 + rx).ceil() as i32,
        (center.y as f64 + ry).ceil() as i32,
        (center.z as f64 + rz).ceil() as i32,
    );
    CuboidSelection::new("", min, max)
}

fn in_ellipsoid(delta: Vec3, rx: f64, ry: f64, rz: f64) -> bool {
    let rx = rx as f32;
    let ry = ry as f32;
    let rz = rz as f32;
    (delta.x / rx).powi(2) + (delta.y / ry).powi(2) + (delta.z / rz).powi(2) <= 1.0 + 1e-4
}

fn run_shape(
    ctx: &mut CommandContext<'_>,
    pattern: BlockPattern,
    mut selection: CuboidSelection,
    label: &str,
    filter: impl Fn(IVec3, Option<&crate::types::StoredBlock>) -> Result<bool> + Send + Sync + 'static,
) -> Result<()> {
    selection.world_id = ctx.world.world_id().to_owned();
    ctx.check_volume(&selection)?;
    let job: EditJob = ctx
        .service
        .engine
        .fill_where(ctx.world, &selection, &pattern, label, filter)?;
    ctx.queue_or_run(job, true)
}

fn sphere(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = split_flags(ctx.args, "hr", SPHERE_USAGE)?;
    if positional.len() != 2 {
        return Err(WorldEditError::Usage(SPHERE_USAGE.to_owned()));
    }
    let pattern = parse_pattern(positional[0])?;
    let radii = parse_radii(positional[1], SPHERE_USAGE)?;
    let (rz, ry, rx) = sphere_radii(&radii);
    let hollow = flags.contains(&'h');
    let mut center = placement(ctx, SPHERE_USAGE)?;
    if flags.contains(&'r') {
        center.y += ry.round() as i32;
    }
    let selection = bounds(center, rx, ry, rz);
    let center = center.as_vec3();
    run_shape(ctx, pattern, selection, "sphere", move |pos, _| {
        let delta = pos.as_vec3() - center;
        let outer = in_ellipsoid(delta, rx, ry, rz);
        let inner = in_ellipsoid(
            delta,
            (rx - 1.0).max(0.0),
            (ry - 1.0).max(0.0),
            (rz - 1.0).max(0.0),
        );
        Ok(outer && (!hollow || !inner))
    })
}

fn hsphere(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = split_flags(ctx.args, "r", HSPHERE_USAGE)?;
    if positional.len() != 2 {
        return Err(WorldEditError::Usage(HSPHERE_USAGE.to_owned()));
    }
    let pattern = parse_pattern(positional[0])?;
    let radii = parse_radii(positional[1], HSPHERE_USAGE)?;
    let (rz, ry, rx) = sphere_radii(&radii);
    let mut center = placement(ctx, HSPHERE_USAGE)?;
    if flags.contains(&'r') {
        center.y += ry.round() as i32;
    }
    let selection = bounds(center, rx, ry, rz);
    let center = center.as_vec3();
    run_shape(ctx, pattern, selection, "hsphere", move |pos, _| {
        let delta = pos.as_vec3() - center;
        let outer = in_ellipsoid(delta, rx, ry, rz);
        let inner = in_ellipsoid(
            delta,
            (rx - 1.0).max(0.0),
            (ry - 1.0).max(0.0),
            (rz - 1.0).max(0.0),
        );
        Ok(outer && !inner)
    })
}

fn cylinder(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = split_flags(ctx.args, "h", CYL_USAGE)?;
    cylinder_impl(
        ctx,
        &flags,
        &positional,
        CYL_USAGE,
        flags.contains(&'h'),
        "cyl",
    )
}

fn hcylinder(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = split_flags(ctx.args, "", HCYL_USAGE)?;
    cylinder_impl(ctx, &flags, &positional, HCYL_USAGE, true, "hcyl")
}

fn cylinder_impl(
    ctx: &mut CommandContext<'_>,
    _flags: &[char],
    positional: &[&str],
    usage: &str,
    hollow: bool,
    label: &str,
) -> Result<()> {
    if positional.len() < 2 || positional.len() > 3 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let pattern = parse_pattern(positional[0])?;
    let radii = parse_radii(positional[1], usage)?;
    let (rz, rx) = cylinder_radii(&radii);
    let height = match positional.get(2) {
        Some(raw) => parse_i32(raw, usage)?,
        None => 1,
    };
    if height < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let center = placement(ctx, usage)?;
    let selection = bounds(center, rx, height as f64 - 1.0, rz);
    let base = center.y;
    run_shape(ctx, pattern, selection, label, move |pos, _| {
        if pos.y < base || pos.y >= base + height {
            return Ok(false);
        }
        let dx = pos.x as f64 - center.x as f64;
        let dz = pos.z as f64 - center.z as f64;
        let outer = (dx / rx).powi(2) + (dz / rz).powi(2) <= 1.0 + 1e-4;
        if !hollow {
            return Ok(outer);
        }
        let inner_x = (rx - 1.0).max(0.0);
        let inner_z = (rz - 1.0).max(0.0);
        let inner = inner_x > 0.0
            && inner_z > 0.0
            && (dx / inner_x).powi(2) + (dz / inner_z).powi(2) <= 1.0 + 1e-4;
        Ok(outer && !inner)
    })
}

fn cone(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = split_flags(ctx.args, "h", CONE_USAGE)?;
    if positional.len() < 2 || positional.len() > 4 {
        return Err(WorldEditError::Usage(CONE_USAGE.to_owned()));
    }
    let pattern = parse_pattern(positional[0])?;
    let radii = parse_radii(positional[1], CONE_USAGE)?;
    let (rz, rx) = cylinder_radii(&radii);
    let height = match positional.get(2) {
        Some(raw) => parse_i32(raw, CONE_USAGE)?,
        None => 1,
    };
    if height < 1 {
        return Err(WorldEditError::Usage(CONE_USAGE.to_owned()));
    }
    let thickness = match positional.get(3) {
        Some(raw) => parse_i32(raw, CONE_USAGE)?,
        None => 1,
    };
    if thickness < 1 {
        return Err(WorldEditError::Usage(CONE_USAGE.to_owned()));
    }
    let hollow = flags.contains(&'h');
    let center = placement(ctx, CONE_USAGE)?;
    let selection = bounds(center, rx, height as f64 - 1.0, rz);
    let base = center.y;
    run_shape(ctx, pattern, selection, "cone", move |pos, _| {
        let dy = pos.y - base;
        if dy < 0 || dy >= height {
            return Ok(false);
        }
        let scale = 1.0 - dy as f64 / height as f64;
        let dx = pos.x as f64 - center.x as f64;
        let dz = pos.z as f64 - center.z as f64;
        let outer = (dx / (rx * scale)).powi(2) + (dz / (rz * scale)).powi(2) <= 1.0 + 1e-4;
        if !hollow {
            return Ok(outer);
        }
        let inner_x = (rx - thickness as f64).max(0.0) * scale;
        let inner_z = (rz - thickness as f64).max(0.0) * scale;
        let inner = inner_x > 0.0
            && inner_z > 0.0
            && (dx / inner_x).powi(2) + (dz / inner_z).powi(2) <= 1.0 + 1e-4;
        Ok(outer && !inner)
    })
}

fn pyramid(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = split_flags(ctx.args, "h", PYRAMID_USAGE)?;
    pyramid_impl(
        ctx,
        &positional,
        PYRAMID_USAGE,
        flags.contains(&'h'),
        "pyramid",
    )
}

fn hpyramid(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (_flags, positional) = split_flags(ctx.args, "", HPYRAMID_USAGE)?;
    pyramid_impl(ctx, &positional, HPYRAMID_USAGE, true, "hpyramid")
}

fn pyramid_impl(
    ctx: &mut CommandContext<'_>,
    positional: &[&str],
    usage: &str,
    hollow: bool,
    label: &str,
) -> Result<()> {
    if positional.len() != 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let pattern = parse_pattern(positional[0])?;
    let size = parse_i32(positional[1], usage)?;
    if size < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let center = placement(ctx, usage)?;
    let selection = bounds(center, size as f64, size as f64, size as f64);
    let base = center.y;
    run_shape(ctx, pattern, selection, label, move |pos, _| {
        let dy = pos.y - base;
        if dy < 0 || dy > size {
            return Ok(false);
        }
        let extent = size - dy;
        let dx = (pos.x - center.x).abs();
        let dz = (pos.z - center.z).abs();
        if dx > extent || dz > extent {
            return Ok(false);
        }
        Ok(!hollow || dx == extent || dz == extent)
    })
}

fn generate(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = split_flags(ctx.args, "chor", GENERATE_USAGE)?;
    if positional.len() < 2 {
        return Err(WorldEditError::Usage(GENERATE_USAGE.to_owned()));
    }
    let pattern = parse_pattern(positional[0])?;
    let source = positional[1..].join(" ");
    let expression =
        Expression::parse(&source).map_err(|error| WorldEditError::Parse(error.to_string()))?;
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    let origin = expression_origin(ctx, &selection, &flags, GENERATE_USAGE)?;
    let hollow = flags.contains(&'h');
    run_generate(
        ctx, pattern, selection, "generate", expression, origin, hollow,
    )
}

fn generate_biome(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (_flags, positional) = split_flags(ctx.args, "chor", GENERATE_BIOME_USAGE)?;
    if positional.len() < 2 {
        return Err(WorldEditError::Usage(GENERATE_BIOME_USAGE.to_owned()));
    }
    Err(WorldEditError::CapabilityUnavailable(
        "generatebiome (the engine has no biome edit job yet)".to_owned(),
    ))
}

fn expression_origin(
    ctx: &CommandContext<'_>,
    selection: &CuboidSelection,
    flags: &[char],
    usage: &str,
) -> Result<IVec3> {
    if flags.contains(&'r') {
        return Ok(IVec3::ZERO);
    }
    if flags.contains(&'c') {
        return Ok((selection.min() + selection.max()) / 2);
    }
    placement(ctx, usage)
}

fn run_generate(
    ctx: &mut CommandContext<'_>,
    pattern: BlockPattern,
    selection: CuboidSelection,
    label: &str,
    expression: Expression,
    origin: IVec3,
    hollow: bool,
) -> Result<()> {
    let accepted = move |pos: IVec3| -> Result<bool> {
        let mut context = EvalContext::new();
        let local = pos - origin;
        context.set_xyz(local.x as f64, local.y as f64, local.z as f64);
        let value = expression
            .eval(&mut context)
            .map_err(|error| WorldEditError::Parse(error.to_string()))?;
        if !value.as_bool() {
            return Ok(false);
        }
        if !hollow {
            return Ok(true);
        }
        for offset in [
            IVec3::X,
            IVec3::NEG_X,
            IVec3::Y,
            IVec3::NEG_Y,
            IVec3::Z,
            IVec3::NEG_Z,
        ] {
            let neighbour = pos + offset;
            let mut context = EvalContext::new();
            let local = neighbour - origin;
            context.set_xyz(local.x as f64, local.y as f64, local.z as f64);
            let value = expression
                .eval(&mut context)
                .map_err(|error| WorldEditError::Parse(error.to_string()))?;
            if !value.as_bool() {
                return Ok(true);
            }
        }
        Ok(false)
    };
    run_shape(ctx, pattern, selection, label, move |pos, _| accepted(pos))
}

fn complete_flags(ctx: &CompletionContext<'_>, flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, flags, ctx.current);
    }
    finish(out)
}

fn complete_sphere(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_flags(ctx, &["-h", "-r", "-hr"])
}

fn complete_hsphere(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_flags(ctx, &["-r"])
}

fn complete_cylinder(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_flags(ctx, &["-h"])
}

fn complete_hcylinder(_ctx: &CompletionContext<'_>) -> Vec<String> {
    Vec::new()
}

fn complete_cone(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_flags(ctx, &["-h"])
}

fn complete_pyramid(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_flags(ctx, &["-h"])
}

fn complete_hpyramid(_ctx: &CompletionContext<'_>) -> Vec<String> {
    Vec::new()
}

fn complete_generate(ctx: &CompletionContext<'_>) -> Vec<String> {
    complete_flags(ctx, &["-c", "-h", "-o", "-r", "-chor"])
}
