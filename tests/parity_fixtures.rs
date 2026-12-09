//! Runs the declarative WorldEdit parity fixtures in `parity/fixtures/*.toml`.
//!
//! Each fixture builds a fresh in-memory `MemoryWorld`, executes a sequence of
//! `WorldEditService` commands and then compares the final world, selection,
//! clipboard and history with the fixture's expectations.  Fixtures are loaded
//! from disk with the crate's normal `toml` dependency, so adding a case needs
//! no Rust changes.
//!
//! This harness intentionally tests through the public command API only.  That
//! keeps the fixtures valid while the engine internals are refactored.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use glam::{IVec3, Vec3};
use serde::Deserialize;
use sunrise_worldedit::{
    AllowAll, CommandResponse, MemoryWorld, ParticleSink, SelectionShape, WorldEditService,
    WorldEditWorld,
};

/// The player every fixture acts as.
const PLAYER: &str = "alice";

#[derive(Debug, Deserialize)]
struct Fixture {
    name: String,
    #[allow(dead_code)]
    description: String,
    #[serde(default = "default_world")]
    world: String,
    #[serde(default)]
    player_position: Option<[i32; 3]>,
    #[serde(default)]
    facing: Option<f32>,
    /// Optional inclusive box seeded with `minecraft:air` before the fixture
    /// runs.  A live server reports air for every loaded cell; `MemoryWorld`
    /// reports `None`, so fixtures that edit empty space must seed it.
    #[serde(default)]
    air_min: Option<[i32; 3]>,
    #[serde(default)]
    air_max: Option<[i32; 3]>,
    #[serde(default)]
    blocks: Vec<BlockSpec>,
    #[serde(default)]
    steps: Vec<Step>,
    #[serde(default)]
    expect: Expect,
}

fn default_world() -> String {
    "test:world".to_owned()
}

#[derive(Debug, Deserialize)]
struct BlockSpec {
    pos: [i32; 3],
    state: String,
}

#[derive(Debug, Default, Deserialize)]
struct Step {
    /// Command line to execute.
    #[serde(default)]
    run: Option<String>,
    /// Execute against this world instead of the fixture's default.
    #[serde(default)]
    world: Option<String>,
    /// Set the player's position before running the step.
    #[serde(default)]
    position: Option<[i32; 3]>,
    /// Set the player's yaw before running the step.
    #[serde(default)]
    facing: Option<f32>,
    /// Advance the queued-edit queue this many ticks instead of running a
    /// command.  A step has either `run` or `tick`.
    #[serde(default)]
    tick: Option<u32>,
    /// Expected error substring.  The command must fail with a message that
    /// contains it.
    #[serde(default)]
    error: Option<String>,
    /// Substrings that must appear in this step's feedback.
    #[serde(default)]
    messages: Vec<String>,
    /// Expected `CommandResponse::blocks_changed`, when the count is part of
    /// the contract.
    #[serde(default)]
    blocks_changed: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
struct Expect {
    #[serde(default)]
    blocks: Vec<BlockSpec>,
    #[serde(default)]
    selection: Option<SelectionSpec>,
    #[serde(default)]
    clipboard: Option<ClipboardSpec>,
    #[serde(default)]
    history: Option<HistorySpec>,
    /// Substrings that must appear somewhere in the whole run's feedback.
    #[serde(default)]
    messages: Vec<String>,
    /// Expected number of jobs still waiting in the per-tick queue.
    #[serde(default)]
    pending: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct SelectionSpec {
    min: [i32; 3],
    max: [i32; 3],
    #[serde(default)]
    shape: Option<String>,
    #[serde(default)]
    volume: Option<u64>,
    #[serde(default)]
    world: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ClipboardSpec {
    origin: [i32; 3],
    source_min: [i32; 3],
    size: [i32; 3],
    #[serde(default)]
    world: Option<String>,
    /// Cells in clipboard-relative coordinates.
    #[serde(default)]
    cells: Vec<BlockSpec>,
}

#[derive(Debug, Deserialize)]
struct HistorySpec {
    #[serde(default)]
    undo: Option<usize>,
    #[serde(default)]
    redo: Option<usize>,
}

struct NullParticles;

impl ParticleSink for NullParticles {
    fn particle(&mut self, _kind: &str, _pos: Vec3) {}
}

#[test]
fn parity_fixtures() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("parity/fixtures");
    let files = fixture_files(&dir);
    assert!(
        !files.is_empty(),
        "no parity fixtures found in {}",
        dir.display()
    );

    let mut failures = Vec::new();
    for path in &files {
        if let Err(error) = run_fixture(path) {
            failures.push(format!(
                "{}: {error}",
                path.strip_prefix(&dir).unwrap_or(path).display()
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} parity fixtures failed:\n\n{}",
        failures.len(),
        files.len(),
        failures.join("\n\n")
    );
}

fn fixture_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", dir.display()))
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    files.sort();
    files
}

fn run_fixture(path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|error| format!("read failed: {error}"))?;
    let fixture: Fixture =
        toml::from_str(&text).map_err(|error| format!("invalid fixture TOML: {error}"))?;
    let label = &fixture.name;

    let modules = tempfile::tempdir().map_err(|error| format!("tempdir failed: {error}"))?;
    let mut service = WorldEditService::new(modules.path());
    if let Some(position) = fixture.player_position {
        service.set_player_pose(PLAYER, vec3(position));
    }
    if let Some(facing) = fixture.facing {
        service.set_player_facing(PLAYER, facing);
    }

    let mut worlds: BTreeMap<String, MemoryWorld> = BTreeMap::new();
    let default = MemoryWorld::new(fixture.world.clone());
    worlds.insert(fixture.world.clone(), default);
    if let (Some(min), Some(max)) = (fixture.air_min, fixture.air_max) {
        let world = worlds
            .get_mut(&fixture.world)
            .expect("default world was inserted");
        seed_air(world, vec3(min), vec3(max))
            .map_err(|error| format!("[{label}] seeding air failed: {error}"))?;
    }
    {
        let world = worlds
            .get_mut(&fixture.world)
            .expect("default world was inserted");
        for block in &fixture.blocks {
            world.put(vec3(block.pos), &block.state);
        }
    }

    let mut all_messages = Vec::new();
    for (index, step) in fixture.steps.iter().enumerate() {
        let step_label = format!("[{label}] step {}", index + 1);
        let world_id = step.world.as_deref().unwrap_or(&fixture.world).to_owned();
        if let Some(position) = step.position {
            service.set_player_pose(PLAYER, vec3(position));
        }
        if let Some(facing) = step.facing {
            service.set_player_facing(PLAYER, facing);
        }

        let world = worlds
            .entry(world_id.clone())
            .or_insert_with(|| MemoryWorld::new(world_id));

        match (step.run.as_deref(), step.tick) {
            (Some(command), None) => {
                let mut sink = Vec::new();
                let result = service.execute(PLAYER, command, &AllowAll, world, &mut sink);
                match (step.error.as_deref(), result) {
                    (Some(expected), Err(error)) => {
                        let text = error.to_string();
                        if !text.contains(expected) {
                            return Err(format!(
                                "{step_label}: `{command}` failed with {text:?}, expected an \
                                 error containing {expected:?}"
                            ));
                        }
                    }
                    (Some(expected), Ok(response)) => {
                        return Err(format!(
                            "{step_label}: `{command}` succeeded, expected an error containing \
                             {expected:?}; messages: {:?}",
                            response.messages
                        ));
                    }
                    (None, Err(error)) => {
                        return Err(format!(
                            "{step_label}: `{command}` failed unexpectedly: {error}"
                        ));
                    }
                    (None, Ok(response)) => {
                        all_messages.extend(sink);
                        check_step_messages(&step_label, command, step, &response)?;
                    }
                }
            }
            (None, Some(ticks)) => {
                let mut particles = NullParticles;
                for tick in 0..ticks {
                    service.tick_world(u64::from(tick), world, &mut particles);
                }
            }
            (Some(_), Some(_)) => {
                return Err(format!(
                    "{step_label}: a step must not set both `run` and `tick`"
                ));
            }
            (None, None) => {
                return Err(format!("{step_label}: a step needs `run` or `tick`"));
            }
        }
    }

    let world = worlds
        .get(&fixture.world)
        .expect("default world was inserted");
    check_blocks(label, "final", world, &fixture.expect.blocks)?;
    check_selection(label, &service, &fixture.expect.selection)?;
    check_clipboard(label, &service, &fixture.expect.clipboard)?;
    check_history(label, &service, &fixture.expect.history)?;

    if let Some(expected) = fixture.expect.pending
        && service.pending.len() != expected
    {
        return Err(format!(
            "[{label}] pending jobs: expected {expected}, actual {}",
            service.pending.len()
        ));
    }

    let joined = all_messages.join("\n");
    for expected in &fixture.expect.messages {
        if !joined.contains(expected) {
            return Err(format!(
                "[{label}] expected feedback containing {expected:?}; got:\n{joined}"
            ));
        }
    }

    Ok(())
}

fn seed_air(world: &mut MemoryWorld, min: IVec3, max: IVec3) -> Result<(), String> {
    if min.x > max.x || min.y > max.y || min.z > max.z {
        return Err(format!("air box is inverted: {min} .. {max}"));
    }
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let pos = IVec3::new(x, y, z);
                if world.block_state(pos).is_none() {
                    world.put(pos, "minecraft:air");
                }
            }
        }
    }
    Ok(())
}

fn check_step_messages(
    label: &str,
    command: &str,
    step: &Step,
    response: &CommandResponse,
) -> Result<(), String> {
    let joined = response.messages.join("\n");
    for expected in &step.messages {
        if !joined.contains(expected) {
            return Err(format!(
                "{label}: `{command}` expected feedback containing {expected:?}; got:\n{joined}"
            ));
        }
    }
    if let Some(expected) = step.blocks_changed
        && response.blocks_changed != expected
    {
        return Err(format!(
            "{label}: `{command}` blocks_changed: expected {expected}, actual {}",
            response.blocks_changed
        ));
    }
    Ok(())
}

fn check_blocks(
    label: &str,
    context: &str,
    world: &dyn WorldEditWorld,
    expected: &[BlockSpec],
) -> Result<(), String> {
    for block in expected {
        let pos = vec3(block.pos);
        let actual = world
            .block_state(pos)
            .unwrap_or_else(|| "minecraft:air".to_owned());
        if actual != block.state {
            return Err(format!(
                "[{label}] {context} block at ({}, {}, {}): expected {:?}, actual {:?}",
                pos.x, pos.y, pos.z, block.state, actual
            ));
        }
    }
    Ok(())
}

fn check_selection(
    label: &str,
    service: &WorldEditService,
    expected: &Option<SelectionSpec>,
) -> Result<(), String> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let actual = service
        .selection(PLAYER)
        .ok_or_else(|| format!("[{label}] expected a selection, but the player has none"))?;
    let (min, max) = (vec3(expected.min), vec3(expected.max));
    if actual.min() != min || actual.max() != max {
        return Err(format!(
            "[{label}] selection bounds: expected ({}, {}, {}) - ({}, {}, {}), actual \
             ({}, {}, {}) - ({}, {}, {})",
            min.x,
            min.y,
            min.z,
            max.x,
            max.y,
            max.z,
            actual.min().x,
            actual.min().y,
            actual.min().z,
            actual.max().x,
            actual.max().y,
            actual.max().z
        ));
    }
    if let Some(shape) = expected.shape.as_deref() {
        let expected_shape = parse_shape(shape)
            .ok_or_else(|| format!("[{label}] unknown expected selection shape {shape:?}"))?;
        if actual.shape != expected_shape {
            return Err(format!(
                "[{label}] selection shape: expected {expected_shape:?}, actual {:?}",
                actual.shape
            ));
        }
    }
    if let Some(volume) = expected.volume
        && actual.volume() != volume
    {
        return Err(format!(
            "[{label}] selection volume: expected {volume}, actual {}",
            actual.volume()
        ));
    }
    if let Some(world) = expected.world.as_deref()
        && actual.world_id != world
    {
        return Err(format!(
            "[{label}] selection world: expected {world:?}, actual {:?}",
            actual.world_id
        ));
    }
    Ok(())
}

fn parse_shape(value: &str) -> Option<SelectionShape> {
    Some(match value {
        "cuboid" => SelectionShape::Cuboid,
        "sphere" => SelectionShape::Sphere,
        "cylinder" => SelectionShape::Cylinder,
        _ => return None,
    })
}

fn check_clipboard(
    label: &str,
    service: &WorldEditService,
    expected: &Option<ClipboardSpec>,
) -> Result<(), String> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let clipboard = service
        .sessions
        .clipboard(PLAYER)
        .ok_or_else(|| format!("[{label}] expected a clipboard, but the player has none"))?;
    if clipboard.origin != vec3(expected.origin) {
        return Err(format!(
            "[{label}] clipboard origin: expected {:?}, actual {:?}",
            vec3(expected.origin),
            clipboard.origin
        ));
    }
    if clipboard.source_min != vec3(expected.source_min) {
        return Err(format!(
            "[{label}] clipboard source_min: expected {:?}, actual {:?}",
            vec3(expected.source_min),
            clipboard.source_min
        ));
    }
    if clipboard.block.size != vec3(expected.size) {
        return Err(format!(
            "[{label}] clipboard size: expected {:?}, actual {:?}",
            vec3(expected.size),
            clipboard.block.size
        ));
    }
    if let Some(world) = expected.world.as_deref()
        && clipboard.world_id != world
    {
        return Err(format!(
            "[{label}] clipboard world: expected {world:?}, actual {:?}",
            clipboard.world_id
        ));
    }
    for cell in &expected.cells {
        let relative = vec3(cell.pos);
        let actual = clipboard
            .block
            .state_at(relative)
            .unwrap_or("minecraft:air")
            .to_owned();
        if actual != cell.state {
            return Err(format!(
                "[{label}] clipboard cell ({}, {}, {}): expected {:?}, actual {:?}",
                relative.x, relative.y, relative.z, cell.state, actual
            ));
        }
    }
    Ok(())
}

fn check_history(
    label: &str,
    service: &WorldEditService,
    expected: &Option<HistorySpec>,
) -> Result<(), String> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let history = service.sessions.histories.get(PLAYER);
    let (undo, redo) = history.map_or((0, 0), |history| (history.undo.len(), history.redo.len()));
    if let Some(expected_undo) = expected.undo
        && undo != expected_undo
    {
        return Err(format!(
            "[{label}] undo stack: expected {expected_undo}, actual {undo}"
        ));
    }
    if let Some(expected_redo) = expected.redo
        && redo != expected_redo
    {
        return Err(format!(
            "[{label}] redo stack: expected {expected_redo}, actual {redo}"
        ));
    }
    Ok(())
}

fn vec3(value: [i32; 3]) -> IVec3 {
    IVec3::new(value[0], value[1], value[2])
}
