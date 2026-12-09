//! Navigation commands: move the player through the world.
//!
//! These commands work from the host's [`WorldEditWorld::player_pose`] and
//! write the destination with [`WorldEditWorld::teleport_player`]. When the
//! host cannot report a pose (or cannot teleport) the command returns
//! [`WorldEditError::CapabilityUnavailable`] instead of silently doing nothing.
//!
//! The engine only has block states, not material solidity, so a block counts
//! as passable when it is air (`air`, `cave_air` or `void_air`). A position the
//! host does not know (`None`) is treated as blocked: navigation never guesses
//! a destination in an unloaded chunk.
//!
//! Build height is not part of `WorldEditConfig`, so this family clamps to the
//! vanilla overworld height, `y = -64..=319` (feet `-64..=318`). This mirrors
//! `//expand vert` in [`super::region`] and is documented here until the
//! platform exposes per-world height limits.
//!
//! `-f` (force flight) teleports without placing a support block; `-g` (force
//! glass) keeps the default glass support. Without a flight capability the
//! default is to place glass below the destination when there is no solid
//! ground; `-g` therefore produces the same block in a host that cannot fly.

use glam::{IVec3, Vec3};

use crate::error::{Result, WorldEditError};
use crate::types::PlayerPose;
use crate::world::WorldEditWorld;

use super::args::nearest_facing;
use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

/// Lowest block a navigation command may stand on or scan.
const MIN_Y: i32 = -64;
/// Highest block a navigation command may scan (the top of the build height).
const MAX_Y: i32 = 319;
/// Highest feet position that still leaves a two-block standing space.
const MAX_FEET_Y: i32 = MAX_Y - 1;
/// How far `/unstuck` searches upward before giving up.
const MAX_UNSTUCK: i32 = 64;
/// How many floors `/ascend` or `/descend` accepts in one call.
const MAX_LEVELS: i32 = 256;
/// Thickest wall `/thru` passes through, in blocks.
const MAX_THRU_WALL: i32 = 8;
/// How far `/jumpto` follows the look ray, in blocks.
const RAYCAST_RANGE: f32 = 200.0;
/// Ray marching step for `/jumpto`, in blocks.
const RAYCAST_STEP: f32 = 0.1;
/// Eye height above the feet used by `/jumpto`.
const EYE_HEIGHT: f32 = 1.62;

const FLAGS: &[&str] = &["-f", "-g"];
const LEVELS: &[&str] = &["1", "2", "3", "4", "5", "10"];
const CLEARANCES: &[&str] = &["0", "1", "2", "3", "5", "10"];
const DISTANCES: &[&str] = &["1", "2", "3", "5", "10", "20", "50", "100"];

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//unstuck",
        &["/unstuck", "/!"],
        &["/unstuck"],
        "sunrise.worldedit.navigation.unstuck",
        unstuck,
    ),
    CommandSpec::new(
        "//ascend",
        &["/ascend", "/asc"],
        &["/ascend [levels]"],
        "sunrise.worldedit.navigation.ascend",
        ascend,
    )
    .with_completion(complete_levels),
    CommandSpec::new(
        "//descend",
        &["/descend", "/desc"],
        &["/descend [levels]"],
        "sunrise.worldedit.navigation.descend",
        descend,
    )
    .with_completion(complete_levels),
    CommandSpec::new(
        "//ceil",
        &["/ceil"],
        &["/ceil [-fg] [clearance]"],
        "sunrise.worldedit.navigation.ceiling",
        ceil,
    )
    .with_completion(complete_ceil),
    CommandSpec::new(
        "//thru",
        &["/thru"],
        &["/thru"],
        "sunrise.worldedit.navigation.thru",
        thru,
    ),
    CommandSpec::new(
        "//jumpto",
        &["/jumpto", "/j"],
        &["/jumpto"],
        "sunrise.worldedit.navigation.jumpto",
        jumpto,
    ),
    CommandSpec::new(
        "//up",
        &["/up"],
        &["/up [-fg] <distance>"],
        "sunrise.worldedit.navigation.up",
        up,
    )
    .with_completion(complete_up),
];

/// `-f` and `-g` are shared by `/ceil` and `/up`.
#[derive(Clone, Copy, Debug, Default)]
struct NavFlags {
    flight: bool,
    glass: bool,
}

impl NavFlags {
    /// Whether the destination should get a glass support block. `-f` keeps the
    /// player in the air; `-g` always asks for glass.
    fn place_glass(self) -> bool {
        self.glass || !self.flight
    }
}

fn unstuck(ctx: &mut CommandContext<'_>) -> Result<()> {
    if !ctx.args.is_empty() {
        return Err(WorldEditError::Usage("/unstuck".to_owned()));
    }
    let pose = require_pose(ctx)?;
    let feet = feet_block(pose);
    let start = feet.y.max(MIN_Y);
    let stop = (feet.y.saturating_add(MAX_UNSTUCK)).min(MAX_FEET_Y);
    for y in start..=stop {
        let target = IVec3::new(feet.x, y, feet.z);
        if is_free(ctx.world, target) {
            return teleport(ctx, pose, target);
        }
    }
    Err(WorldEditError::NotFound(format!(
        "free space within {MAX_UNSTUCK} blocks above ({}, {}, {})",
        feet.x, feet.y, feet.z
    )))
}

fn ascend(ctx: &mut CommandContext<'_>) -> Result<()> {
    let levels = parse_levels(ctx.args)?;
    let pose = require_pose(ctx)?;
    let feet = feet_block(pose);
    let mut y = feet.y;
    for _ in 0..levels {
        y = next_free_above(ctx.world, feet.x, feet.z, y)
            .ok_or_else(|| WorldEditError::NotFound("ceiling to ascend through".to_owned()))?;
    }
    teleport(ctx, pose, IVec3::new(feet.x, y, feet.z))
}

fn descend(ctx: &mut CommandContext<'_>) -> Result<()> {
    let levels = parse_levels(ctx.args)?;
    let pose = require_pose(ctx)?;
    let feet = feet_block(pose);
    let mut y = feet.y;
    for _ in 0..levels {
        y = next_free_below(ctx.world, feet.x, feet.z, y)
            .ok_or_else(|| WorldEditError::NotFound("floor to descend through".to_owned()))?;
    }
    teleport(ctx, pose, IVec3::new(feet.x, y, feet.z))
}

fn ceil(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = parse_nav_args(ctx.args, "/ceil [-fg] [clearance]")?;
    if positional.len() > 1 {
        return Err(WorldEditError::Usage("/ceil [-fg] [clearance]".to_owned()));
    }
    let requested = match positional.first() {
        Some(raw) => parse_non_negative(raw, "/ceil [-fg] [clearance]")?,
        None => 0,
    };
    let pose = require_pose(ctx)?;
    let feet = feet_block(pose);
    let ceiling = first_solid_above(ctx.world, feet.x, feet.z, feet.y.saturating_add(2))
        .ok_or_else(|| WorldEditError::NotFound("ceiling above the player".to_owned()))?;
    let available = (ceiling - 2 - feet.y).max(0);
    let clearance = requested.min(available);
    let target = IVec3::new(feet.x, ceiling - 2 - clearance, feet.z);
    if !in_feet_bounds(target.y) {
        return Err(WorldEditError::OutOfBounds(target));
    }
    if !is_free(ctx.world, target) {
        return Err(WorldEditError::OutOfBounds(target));
    }
    teleport_with_support(ctx, pose, target, flags)
}

fn thru(ctx: &mut CommandContext<'_>) -> Result<()> {
    if !ctx.args.is_empty() {
        return Err(WorldEditError::Usage("/thru".to_owned()));
    }
    let pose = require_pose(ctx)?;
    let feet = feet_block(pose);
    let direction = nearest_facing(pose.yaw).vector();
    let mut cursor = feet + direction;
    let mut walls = 0;
    while in_block_bounds(cursor) && walls < MAX_THRU_WALL {
        if is_solid(ctx.world, cursor) {
            walls += 1;
            cursor += direction;
            continue;
        }
        if walls == 0 {
            return Err(WorldEditError::NotFound("wall to pass through".to_owned()));
        }
        if is_free(ctx.world, cursor) {
            return teleport(ctx, pose, cursor);
        }
        return Err(WorldEditError::OutOfBounds(cursor));
    }
    if walls == 0 {
        Err(WorldEditError::NotFound("wall to pass through".to_owned()))
    } else {
        Err(WorldEditError::Usage(format!(
            "/thru only passes through walls up to {MAX_THRU_WALL} blocks thick"
        )))
    }
}

fn jumpto(ctx: &mut CommandContext<'_>) -> Result<()> {
    if !ctx.args.is_empty() {
        return Err(WorldEditError::Usage("/jumpto".to_owned()));
    }
    let pose = require_pose(ctx)?;
    let tracemask = ctx
        .service
        .sessions
        .player(ctx.player)
        .and_then(|session| session.tracemask.as_ref());
    let hit = match ctx
        .world
        .raycast_target(ctx.player, RAYCAST_RANGE, tracemask)
    {
        Ok(hit) => hit,
        Err(WorldEditError::CapabilityUnavailable(_)) => raycast_from_pose(ctx.world, pose),
        Err(err) => return Err(err),
    };
    let hit = hit.ok_or_else(|| WorldEditError::NotFound("block in sight".to_owned()))?;
    let target = hit + IVec3::Y;
    if !in_feet_bounds(target.y) || !is_free(ctx.world, target) {
        return Err(WorldEditError::OutOfBounds(target));
    }
    teleport(ctx, pose, target)
}

fn raycast_from_pose(world: &dyn WorldEditWorld, pose: PlayerPose) -> Option<IVec3> {
    let feet = feet_block(pose);
    let direction = look_direction(pose.yaw, pose.pitch);
    let eye = pose.pos + Vec3::Y * EYE_HEIGHT;
    let step = RAYCAST_STEP;
    let steps = (RAYCAST_RANGE / step) as i32;
    for index in 1..=steps {
        let sample = eye + direction * (index as f32 * step);
        let pos = IVec3::new(
            sample.x.floor() as i32,
            sample.y.floor() as i32,
            sample.z.floor() as i32,
        );
        if pos == feet || pos == feet + IVec3::Y {
            continue;
        }
        if !in_block_bounds(pos) {
            break;
        }
        if is_solid(world, pos) {
            return Some(pos);
        }
    }
    None
}

fn up(ctx: &mut CommandContext<'_>) -> Result<()> {
    let (flags, positional) = parse_nav_args(ctx.args, "/up [-fg] <distance>")?;
    if positional.len() != 1 {
        return Err(WorldEditError::Usage("/up [-fg] <distance>".to_owned()));
    }
    let distance = parse_positive(positional[0], "/up [-fg] <distance>")?;
    let pose = require_pose(ctx)?;
    let feet = feet_block(pose);
    let requested = feet.y.saturating_add(distance);
    let target_y = requested.min(MAX_FEET_Y);
    let target = IVec3::new(feet.x, target_y, feet.z);
    if target_y <= feet.y {
        return Err(WorldEditError::OutOfBounds(IVec3::new(
            feet.x, requested, feet.z,
        )));
    }
    teleport_with_support(ctx, pose, target, flags)
}

fn require_pose(ctx: &CommandContext<'_>) -> Result<PlayerPose> {
    if !ctx.world.capabilities().blocks {
        return Err(WorldEditError::CapabilityUnavailable(
            "block access".to_owned(),
        ));
    }
    ctx.world
        .player_pose(ctx.player)
        .ok_or_else(|| WorldEditError::CapabilityUnavailable("player pose".to_owned()))
}

fn feet_block(pose: PlayerPose) -> IVec3 {
    IVec3::new(
        pose.pos.x.floor() as i32,
        pose.pos.y.floor() as i32,
        pose.pos.z.floor() as i32,
    )
}

fn teleport(ctx: &mut CommandContext<'_>, pose: PlayerPose, target: IVec3) -> Result<()> {
    if !in_feet_bounds(target.y) {
        return Err(WorldEditError::OutOfBounds(target));
    }
    let destination = PlayerPose {
        pos: Vec3::new(
            target.x as f32 + (pose.pos.x - pose.pos.x.floor()),
            target.y as f32,
            target.z as f32 + (pose.pos.z - pose.pos.z.floor()),
        ),
        yaw: pose.yaw,
        pitch: pose.pitch,
    };
    ctx.world.teleport_player(ctx.player, destination)?;
    ctx.service.positions.insert(ctx.player.to_owned(), target);
    ctx.reply(format!(
        "Teleported to ({}, {}, {})",
        target.x, target.y, target.z
    ));
    Ok(())
}

fn teleport_with_support(
    ctx: &mut CommandContext<'_>,
    pose: PlayerPose,
    target: IVec3,
    flags: NavFlags,
) -> Result<()> {
    if flags.place_glass() {
        place_support(ctx, target)?;
    }
    teleport(ctx, pose, target)
}

fn place_support(ctx: &mut CommandContext<'_>, target: IVec3) -> Result<()> {
    let support = target - IVec3::Y;
    if !in_block_bounds(support) || is_solid(ctx.world, support) {
        return Ok(());
    }
    ctx.world.set_block(support, "minecraft:glass", None)?;
    ctx.world.notify_block(support);
    Ok(())
}

fn parse_levels(args: &[String]) -> Result<i32> {
    if args.len() > 1 {
        return Err(WorldEditError::Usage(
            "/ascend [levels] or /descend [levels]".to_owned(),
        ));
    }
    let levels = match args.first() {
        Some(raw) => parse_positive(raw, "levels")?,
        None => 1,
    };
    Ok(levels.min(MAX_LEVELS))
}

fn parse_nav_args<'a>(args: &'a [String], usage: &str) -> Result<(NavFlags, Vec<&'a str>)> {
    let mut flags = NavFlags::default();
    let mut positional = Vec::new();
    for arg in args {
        let is_flag = arg.len() > 1
            && arg.starts_with('-')
            && arg[1..]
                .chars()
                .all(|ch| matches!(ch, 'f' | 'g' | 'F' | 'G'));
        if is_flag {
            for ch in arg[1..].chars() {
                match ch.to_ascii_lowercase() {
                    'f' => flags.flight = true,
                    'g' => flags.glass = true,
                    _ => {}
                }
            }
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else {
            positional.push(arg.as_str());
        }
    }
    Ok((flags, positional))
}

fn parse_positive(raw: &str, usage: &str) -> Result<i32> {
    let value = raw
        .parse::<i32>()
        .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
    if value < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok(value)
}

fn parse_non_negative(raw: &str, usage: &str) -> Result<i32> {
    let value = raw
        .parse::<i32>()
        .map_err(|_| WorldEditError::Usage(usage.to_owned()))?;
    if value < 0 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok(value)
}

fn is_air_state(state: &str) -> bool {
    let name = state.split('[').next().unwrap_or(state).trim();
    matches!(
        name,
        "air"
            | "cave_air"
            | "void_air"
            | "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
    )
}

fn is_air(world: &dyn WorldEditWorld, pos: IVec3) -> bool {
    world
        .block_state(pos)
        .is_some_and(|state| is_air_state(&state))
}

fn is_solid(world: &dyn WorldEditWorld, pos: IVec3) -> bool {
    world
        .block_state(pos)
        .is_some_and(|state| !is_air_state(&state))
}

/// A destination is usable when both the feet and head blocks are known air.
fn is_free(world: &dyn WorldEditWorld, feet: IVec3) -> bool {
    in_feet_bounds(feet.y) && is_air(world, feet) && is_air(world, feet + IVec3::Y)
}

fn in_block_bounds(pos: IVec3) -> bool {
    (MIN_Y..=MAX_Y).contains(&pos.y)
}

fn in_feet_bounds(y: i32) -> bool {
    (MIN_Y..=MAX_FEET_Y).contains(&y)
}

fn first_solid_above(world: &dyn WorldEditWorld, x: i32, z: i32, start: i32) -> Option<i32> {
    let mut y = start;
    while y <= MAX_Y {
        if is_solid(world, IVec3::new(x, y, z)) {
            return Some(y);
        }
        y += 1;
    }
    None
}

/// The first standing position above the next ceiling, used by `/ascend`.
fn next_free_above(world: &dyn WorldEditWorld, x: i32, z: i32, from_y: i32) -> Option<i32> {
    let ceiling = first_solid_above(world, x, z, from_y.saturating_add(2))?;
    let mut y = ceiling.saturating_add(1);
    while y <= MAX_FEET_Y {
        if is_free(world, IVec3::new(x, y, z)) {
            return Some(y);
        }
        y += 1;
    }
    None
}

/// The first standing position below the next floor, used by `/descend`.
fn next_free_below(world: &dyn WorldEditWorld, x: i32, z: i32, from_y: i32) -> Option<i32> {
    let mut y = from_y.saturating_sub(1);
    while y >= MIN_Y && !is_solid(world, IVec3::new(x, y, z)) {
        y -= 1;
    }
    if y < MIN_Y {
        return None;
    }
    // Skip the whole floor so the destination is in the room underneath it.
    while y >= MIN_Y && is_solid(world, IVec3::new(x, y, z)) {
        y -= 1;
    }
    while y >= MIN_Y {
        if is_free(world, IVec3::new(x, y, z)) {
            return Some(y);
        }
        y -= 1;
    }
    None
}

/// The block-space look direction for a Minecraft yaw/pitch pair.
fn look_direction(yaw: f32, pitch: f32) -> Vec3 {
    let yaw = yaw.to_radians();
    let pitch = pitch.to_radians();
    Vec3::new(
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    )
}

fn complete_levels(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, LEVELS, ctx.current);
    }
    finish(out)
}

fn complete_ceil(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.current.starts_with('-') {
        push_prefix(&mut out, FLAGS, ctx.current);
    } else {
        if ctx.arg_index == 0 {
            push_prefix(&mut out, FLAGS, ctx.current);
        }
        push_prefix(&mut out, CLEARANCES, ctx.current);
    }
    finish(out)
}

fn complete_up(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.current.starts_with('-') {
        push_prefix(&mut out, FLAGS, ctx.current);
    } else {
        if ctx.arg_index == 0 {
            push_prefix(&mut out, FLAGS, ctx.current);
        }
        push_prefix(&mut out, DISTANCES, ctx.current);
    }
    finish(out)
}
