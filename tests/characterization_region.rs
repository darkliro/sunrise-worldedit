//! Characterization tests for the current region-editing commands.
//!
//! The exact reply strings, block counts and resulting block states are the
//! contract the command-registry refactor has to keep.

mod common;

use glam::IVec3;
use sunrise_worldedit::*;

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

fn select(service: &mut WorldEditService, min: IVec3, max: IVec3) {
    service.set_selection("alice", common::selection(min, max));
}

fn air(world: &mut MemoryWorld, min: IVec3, max: IVec3) {
    common::fill_air(world, &common::selection(min, max));
}

fn name_at(world: &MemoryWorld, pos: IVec3) -> Option<String> {
    world
        .block_state(pos)
        .map(|state| common::state_name(&state).to_owned())
}

#[test]
fn set_fills_the_selection_and_reports_the_change_count() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 1, 1));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    let response = exec_ok(&mut service, &mut world, "//set stone");
    assert_eq!(response.messages, vec!["8 blocks changed"]);
    assert_eq!(response.blocks_changed, 8);
    for pos in selection.iter() {
        assert_eq!(
            world.block_state(pos).as_deref(),
            Some("minecraft:stone"),
            "missing stone at {pos}"
        );
    }
}

#[test]
fn set_reports_no_blocks_changed_when_every_cell_already_matches() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    common::fill_air(&mut world, &selection);
    for pos in selection.iter() {
        world.put(pos, "minecraft:stone");
    }
    service.set_selection("alice", selection);

    let response = exec_ok(&mut service, &mut world, "//set stone");
    assert_eq!(response.messages, vec!["No blocks changed"]);
    assert_eq!(response.blocks_changed, 0);
}

#[test]
fn set_rejects_a_missing_pattern() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::new(1, 1, 1));

    match exec(&mut service, &mut world, "//set") {
        Err(WorldEditError::Usage(message)) => assert_eq!(message, "//set <pattern>"),
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn replace_with_a_mask_only_touches_matching_blocks() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:gold_block");
    world.put(IVec3::new(2, 0, 0), "minecraft:stone");
    service.set_selection("alice", selection);

    let response = exec_ok(&mut service, &mut world, "//replace stone dirt");
    assert_eq!(response.messages, vec!["2 blocks changed"]);
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:dirt")
    );
    assert_eq!(
        name_at(&world, IVec3::new(1, 0, 0)).as_deref(),
        Some("minecraft:gold_block")
    );
    assert_eq!(
        name_at(&world, IVec3::new(2, 0, 0)).as_deref(),
        Some("minecraft:dirt")
    );
}

#[test]
fn replace_without_a_mask_skips_air() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    service.set_selection("alice", selection);

    let response = exec_ok(&mut service, &mut world, "//replace dirt");
    assert_eq!(response.messages, vec!["1 blocks changed"]);
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:dirt")
    );
    assert_eq!(
        world.block_state(IVec3::new(1, 0, 0)).as_deref(),
        Some("minecraft:air"),
        "the air cell stays air"
    );

    match exec(&mut service, &mut world, "//replace") {
        Err(WorldEditError::Usage(message)) => assert_eq!(message, "//replace [mask] <pattern>"),
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn walls_builds_every_layer_ring_but_no_lid_or_floor_centre() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    let response = exec_ok(&mut service, &mut world, "//walls stone");
    assert_eq!(response.messages, vec!["24 blocks changed"]);
    for y in 0..=2 {
        assert!(common::is_filled(&world, IVec3::new(0, y, 0)));
        assert!(common::is_filled(&world, IVec3::new(2, y, 1)));
        assert!(!common::is_filled(&world, IVec3::new(1, y, 1)));
    }
    assert!(!common::is_filled(&world, IVec3::new(1, 2, 1)));
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 1)));
    assert_eq!(common::filled_positions(&world, &selection).len(), 24);
}

#[test]
fn faces_and_outline_both_build_the_full_shell() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    assert_eq!(
        exec_ok(&mut service, &mut world, "//faces stone").messages,
        vec!["26 blocks changed"]
    );
    assert_eq!(common::filled_positions(&world, &selection).len(), 26);
    assert!(!common::is_filled(&world, IVec3::new(1, 1, 1)));

    // Reset to air and run the sibling command; this implementation uses the
    // same shell operation for //faces and //outline.
    for pos in selection.iter() {
        world.put(pos, "minecraft:air");
    }
    assert_eq!(
        exec_ok(&mut service, &mut world, "//outline stone").messages,
        vec!["26 blocks changed"]
    );
    assert_eq!(common::filled_positions(&world, &selection).len(), 26);
    assert!(common::is_filled(&world, IVec3::new(1, 2, 1)));
}

#[test]
fn hollow_thickness_and_pattern_control_the_shell() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(4, 4, 4));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    // A thickness of 2 on a 5x5x5 box leaves only the very centre as air.
    let response = exec_ok(&mut service, &mut world, "//hollow 2 stone");
    assert_eq!(response.messages, vec!["124 blocks changed"]);
    assert!(!common::is_filled(&world, IVec3::new(2, 2, 2)));
    assert_eq!(common::filled_positions(&world, &selection).len(), 124);

    // With no pattern the shell keeps its blocks and only the interior is
    // cleared.
    let solid = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    for pos in solid.iter() {
        world.put(pos, "minecraft:stone");
    }
    service.set_selection("alice", solid.clone());
    let response = exec_ok(&mut service, &mut world, "//hollow");
    assert_eq!(response.messages, vec!["1 blocks changed"]);
    assert!(!common::is_filled(&world, IVec3::new(1, 1, 1)));
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(common::filled_positions(&world, &solid).len(), 26);
}

#[test]
fn hollow_rejects_invalid_thickness_or_extra_arguments() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::new(2, 2, 2));

    for command in ["//hollow 0 stone", "//hollow 1 stone dirt"] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::Usage(message)) => {
                assert_eq!(message, "//hollow [thickness] [pattern]");
            }
            other => panic!("{command} should be a usage error, got {other:?}"),
        }
    }
}

#[test]
fn overlay_places_one_layer_above_each_surface() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);
    for x in 0..=2 {
        for z in 0..=2 {
            world.put(IVec3::new(x, 0, z), "minecraft:dirt");
        }
    }
    service.set_selection("alice", selection);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//overlay stone").messages,
        vec!["9 blocks changed"]
    );
    for x in 0..=2 {
        for z in 0..=2 {
            assert_eq!(
                name_at(&world, IVec3::new(x, 1, z)).as_deref(),
                Some("minecraft:stone")
            );
            assert!(!common::is_filled(&world, IVec3::new(x, 2, z)));
        }
    }
}

#[test]
fn stack_repeats_along_a_direction_and_updates_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    air(&mut world, IVec3::ZERO, IVec3::new(1, 2, 1));
    world.put(IVec3::ZERO, "minecraft:stone");
    service.set_selection("alice", selection);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//stack 2 up").messages,
        vec!["2 blocks changed"]
    );
    assert_eq!(
        name_at(&world, IVec3::new(0, 1, 0)).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, IVec3::new(0, 2, 0)).as_deref(),
        Some("minecraft:stone")
    );
    let stacked = service.selection("alice").expect("selection").clone();
    assert_eq!(stacked.min(), IVec3::ZERO);
    assert_eq!(stacked.max(), IVec3::new(1, 2, 1));

    // -a copies only non-air cells of the (now taller) selection.
    air(&mut world, IVec3::new(2, 0, 0), IVec3::new(3, 2, 1));
    assert_eq!(
        exec_ok(&mut service, &mut world, "//stack -a 1 east").messages,
        vec!["3 blocks changed"]
    );
    assert_eq!(
        name_at(&world, IVec3::new(2, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, IVec3::new(2, 1, 0)).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, IVec3::new(2, 2, 0)).as_deref(),
        Some("minecraft:stone")
    );
}

#[test]
fn stack_rejects_invalid_arguments() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::new(1, 0, 1));

    for command in ["//stack 0 up", "//stack 1 up extra", "//stack -x 1"] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::Usage(message)) => {
                assert_eq!(message, "//stack [-aebrs] [-m <mask>] [count] [direction]");
            }
            other => panic!("{command} should be a usage error, got {other:?}"),
        }
    }
}

#[test]
fn move_clears_the_source_and_shifts_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    air(&mut world, IVec3::ZERO, IVec3::new(4, 0, 1));
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 1), "minecraft:dirt");
    select(&mut service, IVec3::ZERO, IVec3::new(1, 0, 1));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//move 2 east").messages,
        vec!["4 blocks changed"]
    );
    assert!(!common::is_filled(&world, IVec3::ZERO));
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 1)));
    assert_eq!(
        name_at(&world, IVec3::new(2, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, IVec3::new(3, 0, 1)).as_deref(),
        Some("minecraft:dirt")
    );
    let moved = service.selection("alice").expect("selection").clone();
    assert_eq!(moved.min(), IVec3::new(2, 0, 0));
    assert_eq!(moved.max(), IVec3::new(3, 0, 1));
}

#[test]
fn move_with_a_leave_pattern_fills_the_source() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    air(&mut world, IVec3::ZERO, IVec3::new(3, 0, 1));
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 1), "minecraft:dirt");
    select(&mut service, IVec3::ZERO, IVec3::new(1, 0, 1));

    // The leave pattern fills every source cell, including the air cells next
    // to the moved blocks: 3 source changes plus 2 pasted non-air cells.
    assert_eq!(
        exec_ok(&mut service, &mut world, "//move 2 east dirt").messages,
        vec!["5 blocks changed"]
    );
    assert_eq!(
        name_at(&world, IVec3::ZERO).as_deref(),
        Some("minecraft:dirt")
    );
    assert_eq!(
        name_at(&world, IVec3::new(1, 0, 1)).as_deref(),
        Some("minecraft:dirt")
    );
    assert_eq!(
        name_at(&world, IVec3::new(2, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, IVec3::new(3, 0, 1)).as_deref(),
        Some("minecraft:dirt")
    );
    let moved = service.selection("alice").expect("selection").clone();
    assert_eq!(moved.min(), IVec3::new(2, 0, 0));
    assert_eq!(moved.max(), IVec3::new(3, 0, 1));
}

#[test]
fn move_ignore_air_does_not_clear_the_destination() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    air(&mut world, IVec3::ZERO, IVec3::new(3, 0, 0));
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(2, 0, 0), "minecraft:gold_block");
    world.put(IVec3::new(3, 0, 0), "minecraft:gold_block");
    select(&mut service, IVec3::ZERO, IVec3::new(1, 0, 0));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//move -a 2 east").messages,
        vec!["2 blocks changed"]
    );
    assert_eq!(
        name_at(&world, IVec3::new(2, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, IVec3::new(3, 0, 0)).as_deref(),
        Some("minecraft:gold_block"),
        "the air clipboard cell must not overwrite the gold destination"
    );
}

#[test]
fn cuboid_only_commands_reject_a_non_cuboid_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sphere =
        common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)).with_shape(SelectionShape::Sphere);
    common::fill_air(
        &mut world,
        &common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)),
    );
    service.set_selection("alice", sphere);

    for (command, name) in [
        ("//walls stone", "//walls"),
        ("//faces stone", "//faces"),
        ("//outline stone", "//outline"),
        ("//hollow stone", "//hollow"),
        ("//overlay stone", "//overlay"),
        ("//stack 1 north", "//stack"),
        ("//move 1 north", "//move"),
    ] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::Usage(message)) => {
                assert_eq!(
                    message,
                    format!("{name} needs a cuboid selection (current selection is Sphere)"),
                    "command {command}"
                );
            }
            other => panic!("{command} should reject a sphere, got {other:?}"),
        }
    }
}
