//! Shared helpers for the `sunrise-worldedit` integration tests.
//!
//! Everything here is deterministic and self-contained: no network, no clock,
//! no files outside a `tempfile` directory.

#![allow(dead_code)]

use glam::IVec3;
use sunrise_core::nbt::JavaString;
use sunrise_worldedit::*;

/// The dimension used by in-memory test worlds.
pub const WORLD: &str = "test:world";

/// A normalized selection in [`WORLD`].
pub fn selection(a: IVec3, b: IVec3) -> CuboidSelection {
    CuboidSelection::new(WORLD, a, b)
}

pub fn dp(state: &str) -> ParsedState {
    parse_block_state(state).unwrap_or_else(|e| panic!("parse_block_state({state:?}) failed: {e}"))
}

pub fn pat(pattern: &str) -> BlockPattern {
    parse_pattern(pattern).unwrap_or_else(|e| panic!("parse_pattern({pattern:?}) failed: {e}"))
}

pub fn mask(pattern: &str) -> BlockMask {
    parse_mask(pattern).unwrap_or_else(|e| panic!("parse_mask({pattern:?}) failed: {e}"))
}

/// Run a job to completion, regardless of its budget.
pub fn run_job(engine: &EditEngine, world: &mut dyn WorldEditWorld, job: &mut EditJob) {
    for _ in 0..1_000_000 {
        if job.done {
            return;
        }
        engine.run(world, job).expect("edit job failed");
    }
    panic!("edit job did not finish");
}

/// Build, run and return a fresh job from `set`.
pub fn set_and_run(
    engine: &EditEngine,
    world: &mut dyn WorldEditWorld,
    selection: &CuboidSelection,
    pattern: &BlockPattern,
) -> EditJob {
    let mut job = engine.set(world, selection, pattern, "set").expect("set");
    run_job(engine, world, &mut job);
    job
}

/// Whether a canonical state string names an air variant.
pub fn is_air(state: &str) -> bool {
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

/// The state at `pos`, treating an absent block as air.
pub fn state_or_air(world: &dyn WorldEditWorld, pos: IVec3) -> String {
    world
        .block_state(pos)
        .unwrap_or_else(|| "minecraft:air".to_owned())
}

/// Whether the world holds a non-air block at `pos`.
pub fn is_filled(world: &dyn WorldEditWorld, pos: IVec3) -> bool {
    world.block_state(pos).is_some_and(|state| !is_air(&state))
}

/// Every position of `selection` that holds a non-air block.
pub fn filled_positions(world: &dyn WorldEditWorld, selection: &CuboidSelection) -> Vec<IVec3> {
    selection
        .iter()
        .filter(|&pos| is_filled(world, pos))
        .collect()
}

/// The plain registry name of a canonical state (no `[...]` part).
pub fn state_name(state: &str) -> &str {
    state.split('[').next().unwrap_or(state)
}

/// Give every cell of `selection` a defined air block.
///
/// `MemoryWorld` reports `None` for a position it has never seen, while a live
/// server reports air for any loaded chunk. Seeding air makes the in-memory
/// world behave like a loaded one for edits that start from empty space.
pub fn fill_air(world: &mut MemoryWorld, selection: &CuboidSelection) {
    for pos in selection.iter() {
        if world.block_state(pos).is_none() {
            world.put(pos, "minecraft:air");
        }
    }
}

// ---------------------------------------------------------------------------
// Small NBT helpers, enough to build block-entity tags in tests.
// ---------------------------------------------------------------------------

pub fn nbt_str(value: &str) -> Nbt {
    Nbt::String(JavaString::from(value))
}

pub fn nbt_int(value: i32) -> Nbt {
    Nbt::Int(value)
}

pub fn nbt_compound(entries: impl IntoIterator<Item = (&'static str, Nbt)>) -> Nbt {
    Nbt::compound(entries)
}

pub fn nbt_get_int(tag: &Nbt, key: &str) -> Option<i32> {
    match tag.get(key)? {
        Nbt::Byte(v) => Some(i32::from(*v)),
        Nbt::Short(v) => Some(i32::from(*v)),
        Nbt::Int(v) => Some(*v),
        Nbt::Long(v) => Some(*v as i32),
        _ => None,
    }
}

pub fn nbt_get_str(tag: &Nbt, key: &str) -> Option<String> {
    match tag.get(key)? {
        Nbt::String(value) => Some(value.to_string_lossy()),
        _ => None,
    }
}

/// A chest block-entity tag at `pos`, carrying its position and an item id.
pub fn chest_nbt(pos: IVec3, item: &str) -> Nbt {
    nbt_compound([
        ("id", nbt_str("minecraft:chest")),
        ("x", nbt_int(pos.x)),
        ("y", nbt_int(pos.y)),
        ("z", nbt_int(pos.z)),
        ("CustomName", nbt_str(item)),
    ])
}
