//! Characterization tests for undo, redo and history bookkeeping.
//!
//! These pin the current reply text, the before/after replay semantics, the
//! per-player stack limits and the cross-world guard.

mod common;

use glam::{IVec3, Vec3};
use sunrise_worldedit::*;

struct NullParticles;

impl ParticleSink for NullParticles {
    fn particle(&mut self, _kind: &str, _pos: Vec3) {}
}

fn service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    (WorldEditService::new(dir.path()), dir)
}

fn exec(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> Result<CommandResponse> {
    let mut sink: Vec<String> = Vec::new();
    service.execute("alice", command, &AllowAll, world, &mut sink)
}

fn exec_ok(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> CommandResponse {
    exec(service, world, command).unwrap_or_else(|e| panic!("command {command:?} failed: {e}"))
}

fn name_at(world: &MemoryWorld, pos: IVec3) -> Option<String> {
    world
        .block_state(pos)
        .map(|state| common::state_name(&state).to_owned())
}

#[test]
fn undo_and_redo_report_the_replayed_block_counts() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    assert_eq!(
        exec_ok(&mut service, &mut world, "//set stone").messages,
        vec!["2 blocks changed"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo").messages,
        vec!["Undid 2 blocks"]
    );
    assert!(!common::is_filled(&world, IVec3::ZERO));
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 0)));

    let response = exec_ok(&mut service, &mut world, "//redo");
    assert_eq!(response.messages, vec!["Redid 2 blocks"]);
    assert_eq!(response.blocks_changed, 2);
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, IVec3::new(1, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );
}

#[test]
fn empty_history_reports_nothing_to_do() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo").messages,
        vec!["Nothing to undo"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//redo").messages,
        vec!["Nothing to redo"]
    );
}

#[test]
fn undo_count_argument_and_zero_clamp() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    exec_ok(&mut service, &mut world, "//set stone");
    exec_ok(&mut service, &mut world, "//set dirt");
    exec_ok(&mut service, &mut world, "//set gold_block");
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 3);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo 2").messages,
        vec!["Undid 2 blocks"]
    );
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:stone")
    );

    assert_eq!(
        exec_ok(&mut service, &mut world, "//redo 1").messages,
        vec!["Redid 1 blocks"]
    );
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:dirt")
    );

    // `//undo 0` is clamped up to one step rather than doing nothing.
    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo 0").messages,
        vec!["Undid 1 blocks"]
    );
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:stone")
    );
}

#[test]
fn a_new_edit_clears_the_redo_stack() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    exec_ok(&mut service, &mut world, "//set stone");
    exec_ok(&mut service, &mut world, "//undo");
    assert_eq!(service.sessions.history_mut("alice").redo_len(), 1);

    exec_ok(&mut service, &mut world, "//set dirt");
    assert_eq!(
        service.sessions.history_mut("alice").redo_len(),
        0,
        "recording a fresh edit drops the redo chain"
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//redo").messages,
        vec!["Nothing to redo"]
    );
}

#[test]
fn clearhistory_empties_undo_redo_and_pending_edits() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.engine.budget_per_tick = 1;
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    assert_eq!(
        exec_ok(&mut service, &mut world, "//set stone").messages,
        vec!["Queued 2 blocks"]
    );
    assert_eq!(service.pending.len(), 1);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//clearhistory").messages,
        vec!["History cleared"]
    );
    assert!(service.pending.is_empty(), "pending jobs are dropped too");
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 0);
    assert_eq!(service.sessions.history_mut("alice").redo_len(), 0);

    let mut sink = NullParticles;
    let written = service.tick_world(0, &mut world, &mut sink);
    assert_eq!(written, 0);
    assert_eq!(common::filled_positions(&world, &selection).len(), 0);

    // A redo stack is cleared as well.
    exec_ok(&mut service, &mut world, "//fast");
    exec_ok(&mut service, &mut world, "//set stone");
    exec_ok(&mut service, &mut world, "//undo");
    assert_eq!(service.sessions.history_mut("alice").redo_len(), 1);
    exec_ok(&mut service, &mut world, "//clearhistory");
    assert_eq!(service.sessions.history_mut("alice").redo_len(), 0);
}

#[test]
fn undo_refuses_history_from_another_world() {
    let (mut service, _dir) = service();
    let mut world_a = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 1, 1));
    common::fill_air(&mut world_a, &selection);
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world_a, "//set stone");
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 1);

    let mut world_b = MemoryWorld::new("test:other");
    common::fill_air(&mut world_b, &selection);
    match exec(&mut service, &mut world_b, "//undo") {
        Err(WorldEditError::NotFound(name)) => {
            assert_eq!(name, "history entry from test:world");
            assert_eq!(
                WorldEditError::NotFound(name).to_string(),
                "history entry from test:world does not exist"
            );
        }
        other => panic!("expected NotFound, got {other:?}"),
    }
    // Current behavior: the entry is popped before the world guard rejects it.
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 0);
    for pos in selection.iter() {
        assert_eq!(
            name_at(&world_b, pos).as_deref(),
            Some("minecraft:air"),
            "world B was modified at {pos}"
        );
    }
}

#[test]
fn redo_refuses_history_from_another_world() {
    let (mut service, _dir) = service();
    let mut world_a = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world_a, &selection);
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world_a, "//set stone");
    exec_ok(&mut service, &mut world_a, "//undo");
    assert_eq!(service.sessions.history_mut("alice").redo_len(), 1);

    let mut world_b = MemoryWorld::new("test:other");
    common::fill_air(&mut world_b, &selection);
    match exec(&mut service, &mut world_b, "//redo") {
        Err(WorldEditError::NotFound(name)) => {
            assert_eq!(name, "history entry from test:world");
        }
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert_eq!(
        service.sessions.history_mut("alice").redo_len(),
        0,
        "the redo entry is popped before the world guard rejects it"
    );
    assert!(!common::is_filled(&world_b, IVec3::ZERO));
}

#[test]
fn history_limit_keeps_only_the_newest_entries() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());
    service.sessions.history_mut("alice").limit = 2;

    exec_ok(&mut service, &mut world, "//set stone");
    exec_ok(&mut service, &mut world, "//set dirt");
    exec_ok(&mut service, &mut world, "//set gold_block");
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 2);

    exec_ok(&mut service, &mut world, "//undo");
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:dirt")
    );
    exec_ok(&mut service, &mut world, "//undo");
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo").messages,
        vec!["Nothing to undo"],
        "the oldest (stone) entry was dropped by the limit"
    );
}

#[test]
fn recorded_history_keeps_the_command_labels() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    exec_ok(&mut service, &mut world, "//set stone");
    exec_ok(&mut service, &mut world, "//replace stone dirt");
    exec_ok(&mut service, &mut world, "//copy");
    service.set_player_pose("alice", IVec3::new(20, 0, 0));
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(20, 0, 0), IVec3::new(21, 0, 0)),
    );
    exec_ok(&mut service, &mut world, "//paste");

    let labels: Vec<String> = service
        .sessions
        .history_mut("alice")
        .undo
        .iter()
        .map(|entry| entry.label.clone())
        .collect();
    assert_eq!(labels, vec!["set", "replace", "paste"]);
}
