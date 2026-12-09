//! Generation commands: shapes and expression fills around the caller.

use std::collections::HashMap;

use glam::{IVec3, Vec3};

use crate::error::{Result, WorldEditError};
use crate::model::expression::{EvalContext, Expression};
use crate::pattern::{parse_block_state, parse_pattern};
use crate::types::{BlockPattern, CuboidSelection, StoredBlock};
use crate::world::{ChunkReadiness, chunks_of};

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
const FEATURE_USAGE: &str = "//feature <feature>";
const FORESTGEN_USAGE: &str = "/forestgen [size] [type] [density]";
const PUMPKINS_USAGE: &str = "/pumpkins [size]";
const STRUCTURE_USAGE: &str = "//structure <feature>";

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
    CommandSpec::new(
        "//feature",
        &["/feature"],
        &[FEATURE_USAGE],
        "sunrise.worldedit.generation.feature",
        feature,
    )
    .with_completion(complete_feature),
    CommandSpec::new(
        "/forestgen",
        &["//forestgen"],
        &[FORESTGEN_USAGE],
        "sunrise.worldedit.generation.forest",
        forestgen,
    )
    .with_completion(complete_forestgen),
    CommandSpec::new(
        "/pumpkins",
        &["//pumpkins"],
        &[PUMPKINS_USAGE],
        "sunrise.worldedit.generation.pumpkins",
        pumpkins,
    ),
    CommandSpec::new(
        "//structure",
        &["/structure"],
        &[STRUCTURE_USAGE],
        "sunrise.worldedit.generation.structure",
        structure,
    )
    .with_completion(complete_structure),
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

fn gen_coord_hash(x: i32, y: i32, z: i32, seed: u64) -> u64 {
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

fn ensure_gen_chunks(ctx: &mut CommandContext<'_>, selection: &CuboidSelection) -> Result<()> {
    let chunks = chunks_of(selection);
    match ctx.world.ensure_chunks(&chunks) {
        ChunkReadiness::Ready => Ok(()),
        ChunkReadiness::Pending(missing) => Err(WorldEditError::ChunkPending(missing)),
        ChunkReadiness::Failed(failed) => Err(WorldEditError::ChunkUnavailable(failed)),
    }
}

fn block_is_air(block: Option<&StoredBlock>) -> bool {
    block
        .and_then(|b| parse_block_state(&b.state).ok())
        .is_none_or(|state| state.is_air())
}

fn feature(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() != 1 {
        return Err(WorldEditError::Usage(FEATURE_USAGE.to_owned()));
    }
    let raw = ctx.args[0].trim();
    if raw.is_empty() {
        return Err(WorldEditError::Usage(FEATURE_USAGE.to_owned()));
    }
    let name = raw
        .strip_prefix("minecraft:")
        .unwrap_or(raw)
        .to_ascii_lowercase();
    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_gen_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let center = (min + max) / 2;
    let base = IVec3::new(center.x, min.y, center.z);
    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();

    match name.as_str() {
        "oak" | "birch" | "spruce" | "jungle" | "acacia" | "dark_oak" | "cherry" | "mangrove" => {
            let (log, leaves) = super::region::tree_materials(&name)?;
            super::region::place_tree_blocks(base, log, leaves, &selection, &mut writes);
        }
        "ore_diamond" | "ore_iron" | "ore_coal" | "ore_gold" | "ore_emerald" | "ore_copper" => {
            let ore = match name.as_str() {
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
                            let pos = center + IVec3::new(dx, dy, dz);
                            if selection.contains(pos) {
                                writes.insert(
                                    pos,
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
        }
        "lake_water" | "lake_lava" => {
            let fluid = if name == "lake_lava" {
                "minecraft:lava"
            } else {
                "minecraft:water"
            };
            for z in min.z..=max.z {
                for x in min.x..=max.x {
                    let pos = IVec3::new(x, min.y, z);
                    writes.insert(
                        pos,
                        StoredBlock {
                            state: fluid.to_owned(),
                            nbt: None,
                        },
                    );
                }
            }
        }
        "ice_spike" => {
            for y in min.y..=max.y {
                let pos = IVec3::new(center.x, y, center.z);
                writes.insert(
                    pos,
                    StoredBlock {
                        state: "minecraft:packed_ice".to_owned(),
                        nbt: None,
                    },
                );
            }
        }
        "boulder" | "forest_rock" => {
            for dz in -1..=1 {
                for dy in 0..=1 {
                    for dx in -1..=1 {
                        let pos = base + IVec3::new(dx, dy, dz);
                        if selection.contains(pos) {
                            writes.insert(
                                pos,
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
        _ => {
            let valid = name.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '/' | '.')
            });
            if !valid {
                return Err(WorldEditError::Usage(format!("unknown feature '{raw}'")));
            }
            writes.insert(
                base,
                StoredBlock {
                    state: "minecraft:mossy_cobblestone".to_owned(),
                    nbt: None,
                },
            );
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "feature", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn forestgen(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 3 {
        return Err(WorldEditError::Usage(FORESTGEN_USAGE.to_owned()));
    }
    let size = match ctx.args.first() {
        Some(raw) => parse_i32(raw, FORESTGEN_USAGE)?,
        None => 10,
    };
    if size < 1 {
        return Err(WorldEditError::Usage(FORESTGEN_USAGE.to_owned()));
    }
    let tree_type = ctx.args.get(1).map(String::as_str).unwrap_or("oak");
    let (log, leaves) = super::region::tree_materials(tree_type)?;
    let density = match ctx.args.get(2) {
        Some(raw) => {
            let v = raw
                .parse::<f64>()
                .map_err(|_| WorldEditError::Usage(FORESTGEN_USAGE.to_owned()))?;
            if !v.is_finite() || !(0.0..=100.0).contains(&v) {
                return Err(WorldEditError::Usage(FORESTGEN_USAGE.to_owned()));
            }
            v
        }
        None => 5.0,
    };

    let origin = placement(ctx, FORESTGEN_USAGE)?;
    let min = origin + IVec3::new(-size, -2, -size);
    let max = origin + IVec3::new(size, 8, size);
    let selection = CuboidSelection::new(ctx.world.world_id().to_owned(), min, max);
    ctx.check_volume(&selection)?;
    ensure_gen_chunks(ctx, &selection)?;

    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    let mut trunks: Vec<(i32, i32)> = Vec::new();
    for z in (origin.z - size)..=(origin.z + size) {
        for x in (origin.x - size)..=(origin.x + size) {
            if trunks
                .iter()
                .any(|&(tx, tz)| (tx - x).abs() <= 2 && (tz - z).abs() <= 2)
            {
                continue;
            }
            let h = gen_coord_hash(x, origin.y, z, 0xF0E6);
            let roll = (h % 10_000) as f64 / 100.0;
            if roll >= density {
                continue;
            }
            let mut place_y = origin.y;
            for y in (min.y..max.y).rev() {
                if !block_is_air(ctx.world.stored_block(IVec3::new(x, y, z)).as_ref()) {
                    place_y = y + 1;
                    break;
                }
            }
            trunks.push((x, z));
            super::region::place_tree_blocks(
                IVec3::new(x, place_y, z),
                log,
                leaves,
                &selection,
                &mut writes,
            );
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "forestgen", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn pumpkins(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage(PUMPKINS_USAGE.to_owned()));
    }
    let size = match ctx.args.first() {
        Some(raw) => parse_i32(raw, PUMPKINS_USAGE)?,
        None => 10,
    };
    if size < 1 {
        return Err(WorldEditError::Usage(PUMPKINS_USAGE.to_owned()));
    }
    let origin = placement(ctx, PUMPKINS_USAGE)?;
    let min = origin + IVec3::new(-size, -2, -size);
    let max = origin + IVec3::new(size, 4, size);
    let selection = CuboidSelection::new(ctx.world.world_id().to_owned(), min, max);
    ctx.check_volume(&selection)?;
    ensure_gen_chunks(ctx, &selection)?;

    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    for z in (origin.z - size)..=(origin.z + size) {
        for x in (origin.x - size)..=(origin.x + size) {
            let h = gen_coord_hash(x, origin.y, z, 0x9001);
            let roll = h % 100;
            if roll >= 15 {
                continue;
            }
            let mut place_y = origin.y;
            for y in (min.y..max.y).rev() {
                if !block_is_air(ctx.world.stored_block(IVec3::new(x, y, z)).as_ref()) {
                    place_y = y + 1;
                    break;
                }
            }
            let pos = IVec3::new(x, place_y, z);
            if selection.contains(pos) {
                let state = if roll < 10 {
                    "minecraft:pumpkin"
                } else {
                    "minecraft:oak_leaves"
                };
                writes.insert(
                    pos,
                    StoredBlock {
                        state: state.to_owned(),
                        nbt: None,
                    },
                );
            }
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "pumpkins", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn structure(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() != 1 {
        return Err(WorldEditError::Usage(STRUCTURE_USAGE.to_owned()));
    }
    let raw = ctx.args[0].trim();
    if raw.is_empty() {
        return Err(WorldEditError::Usage(STRUCTURE_USAGE.to_owned()));
    }
    let name = raw
        .strip_prefix("minecraft:")
        .unwrap_or(raw)
        .to_ascii_lowercase();
    let valid = name.chars().all(|c| {
        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '/' | '.')
    });
    if !valid {
        return Err(WorldEditError::Usage(format!("unknown structure '{raw}'")));
    }

    let selection = ctx.edit_selection(ctx.world.world_id())?;
    ctx.check_volume(&selection)?;
    ensure_gen_chunks(ctx, &selection)?;

    let (min, max) = (selection.min(), selection.max());
    let (floor_mat, wall_mat, roof_mat) = match name.as_str() {
        "desert_pyramid" => (
            "minecraft:sandstone",
            "minecraft:cut_sandstone",
            "minecraft:sandstone",
        ),
        "igloo" => (
            "minecraft:snow_block",
            "minecraft:snow_block",
            "minecraft:packed_ice",
        ),
        "ruined_portal" => (
            "minecraft:netherrack",
            "minecraft:obsidian",
            "minecraft:crying_obsidian",
        ),
        "swamp_hut" => (
            "minecraft:spruce_planks",
            "minecraft:oak_log",
            "minecraft:spruce_planks",
        ),
        "pillager_outpost" => (
            "minecraft:cobblestone",
            "minecraft:dark_oak_log",
            "minecraft:dark_oak_planks",
        ),
        _ => (
            "minecraft:cobblestone",
            "minecraft:oak_planks",
            "minecraft:oak_log",
        ),
    };

    let mut writes: HashMap<IVec3, StoredBlock> = HashMap::new();
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let on_wall = x == min.x || x == max.x || z == min.z || z == max.z;
                let state = if y == min.y {
                    Some(floor_mat)
                } else if y == max.y {
                    Some(roof_mat)
                } else if on_wall {
                    Some(wall_mat)
                } else {
                    Some("minecraft:air")
                };
                if let Some(s) = state {
                    writes.insert(
                        IVec3::new(x, y, z),
                        StoredBlock {
                            state: s.to_owned(),
                            nbt: None,
                        },
                    );
                }
            }
        }
    }

    let job =
        ctx.service
            .engine
            .rewrite_where(ctx.world, &selection, "structure", move |pos, _| {
                writes.get(&pos).cloned()
            })?;
    ctx.queue_or_run(job, true)
}

fn complete_feature(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(
            &mut out,
            &[
                "oak",
                "birch",
                "spruce",
                "ore_diamond",
                "ore_iron",
                "lake_water",
                "ice_spike",
                "boulder",
            ],
            ctx.current,
        );
    }
    finish(out)
}

fn complete_forestgen(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 1 {
        push_prefix(
            &mut out,
            &[
                "oak", "birch", "spruce", "jungle", "acacia", "dark_oak", "cherry",
            ],
            ctx.current,
        );
    }
    finish(out)
}

fn complete_structure(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(
            &mut out,
            &[
                "village",
                "desert_pyramid",
                "igloo",
                "ruined_portal",
                "swamp_hut",
                "pillager_outpost",
            ],
            ctx.current,
        );
    }
    finish(out)
}
