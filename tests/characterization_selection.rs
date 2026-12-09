//! Characterization tests for the current selection command surface.
//!
//! These pin the exact feedback text and the selection geometry that the
//! command-registry refactor must preserve. They are deliberately written
//! against the public `WorldEditService` API, not command internals.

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
    // Keep the response only: `execute` records every reply in both the
    // response and the sink, so appending the sink would duplicate messages.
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

fn assert_bounds(service: &WorldEditService, min: IVec3, max: IVec3) {
    let selection = service.selection("alice").expect("selection");
    assert_eq!(selection.min(), min, "selection minimum");
    assert_eq!(selection.max(), max, "selection maximum");
}

#[test]
fn sel_reports_shape_and_shape_aware_volume() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//sel").messages,
        vec!["Selection type: cuboid"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//sel sphere").messages,
        vec!["Selection type: sphere"]
    );

    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos1 0 0 0").messages,
        vec!["Position 1 set to (0, 0, 0)"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos2 2 2 2").messages,
        vec!["Position 2 set to (2, 2, 2)"]
    );

    // A 3x3x3 sphere keeps the centre, faces and edges (19 blocks) and drops
    // its eight corners under the current radius rule.
    assert_eq!(
        exec_ok(&mut service, &mut world, "//sel").messages,
        vec!["Selection type: sphere (19 blocks)"]
    );
    // A 3x3x3 cylinder keeps the full 5-wide disc at every layer (27 blocks).
    assert_eq!(
        exec_ok(&mut service, &mut world, "//sel cylinder").messages,
        vec!["Selection type: cylinder (27 blocks)"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//sel cuboid").messages,
        vec!["Selection type: cuboid (27 blocks)"]
    );

    match exec(&mut service, &mut world, "//sel pyramid") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//sel [cuboid|sphere|cylinder]");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn changing_shape_retags_an_existing_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::new(2, 2, 2));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//sel sphere").messages,
        vec!["Selection type: sphere (19 blocks)"]
    );
    assert_eq!(
        service.selection("alice").expect("selection").shape,
        SelectionShape::Sphere
    );
}

#[test]
fn size_reports_exact_dimensions_and_volume() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::new(-1, 2, 3), IVec3::new(2, 3, 5));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//size").messages,
        vec!["Selection size: 4x2x3 (24 blocks)"]
    );
}

#[test]
fn count_reports_matches_and_the_no_match_message() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:stone");
    world.put(IVec3::new(2, 0, 0), "minecraft:dirt");
    service.set_selection("alice", selection);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//count").messages,
        vec!["3 blocks matched"],
        "without a mask, //count counts every non-air block"
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//count stone").messages,
        vec!["2 blocks matched"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//count gold_block").messages,
        vec!["No blocks matched"]
    );
}

#[test]
fn distribution_sorts_by_count_then_state_and_keeps_air() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(3, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:stone");
    world.put(IVec3::new(2, 0, 0), "minecraft:dirt");
    service.set_selection("alice", selection);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//distr").messages,
        vec![
            "50.0% minecraft:stone (2)",
            "25.0% minecraft:air (1)",
            "25.0% minecraft:dirt (1)",
        ]
    );
}

#[test]
fn distribution_reports_an_empty_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    // No stored blocks at all: the distribution has no entries.
    select(&mut service, IVec3::ZERO, IVec3::new(1, 0, 1));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//distr").messages,
        vec!["No blocks in the selection"]
    );
}

#[test]
fn expand_and_contract_cover_every_direction() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let min = IVec3::ZERO;
    let max = IVec3::new(4, 2, 4);

    let cases = [
        ("north", IVec3::new(0, 0, -2), max),
        ("south", min, IVec3::new(4, 2, 6)),
        ("east", min, IVec3::new(6, 2, 4)),
        ("west", IVec3::new(-2, 0, 0), max),
        ("up", min, IVec3::new(4, 4, 4)),
        ("down", IVec3::new(0, -2, 0), max),
    ];
    for (direction, want_min, want_max) in cases {
        select(&mut service, min, max);
        exec_ok(&mut service, &mut world, &format!("//expand 2 {direction}"));
        assert_bounds(&service, want_min, want_max);
    }

    // Pin one exact reply: north grows by two z-layers (5 * 3 * 7 = 105).
    select(&mut service, min, max);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//expand 2 north").messages,
        vec!["Selection expanded to (0, 0, -2) - (4, 2, 4) (105 blocks)"]
    );

    let contracts = [
        ("north", IVec3::new(0, 0, 2), max),
        ("south", min, IVec3::new(4, 2, 2)),
        ("east", min, IVec3::new(2, 2, 4)),
        ("west", IVec3::new(2, 0, 0), max),
        ("up", min, IVec3::new(4, 0, 4)),
        ("down", IVec3::new(0, 2, 0), max),
    ];
    for (direction, want_min, want_max) in contracts {
        select(&mut service, min, max);
        exec_ok(
            &mut service,
            &mut world,
            &format!("//contract 2 {direction}"),
        );
        assert_bounds(&service, want_min, want_max);
    }
}

#[test]
fn directionless_expand_contract_and_vert_geometry() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let min = IVec3::ZERO;
    let max = IVec3::new(4, 2, 4);

    select(&mut service, min, max);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//expand vert").messages,
        vec!["Selection expanded to (0, -64, 0) - (4, 319, 4) (9600 blocks)"]
    );
    assert_bounds(&service, IVec3::new(0, -64, 0), IVec3::new(4, 319, 4));

    select(&mut service, min, max);
    exec_ok(&mut service, &mut world, "//expand");
    assert_bounds(&service, IVec3::splat(-10), IVec3::new(14, 12, 14));

    // Directionless contract shrinks x/z by two and y by one (the per-axis
    // half-size clamp), leaving a single centre block.
    select(&mut service, min, max);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//contract 9").messages,
        vec!["Selection contracted to (2, 1, 2) - (2, 1, 2) (1 blocks)"]
    );

    match exec(&mut service, &mut world, "//contract vert") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//contract <amount> [direction]");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn expand_rejects_bad_amounts_and_directions() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::new(2, 2, 2));

    match exec(&mut service, &mut world, "//expand -1 north") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//expand <amount> [direction]");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
    match exec(&mut service, &mut world, "//expand 1 sideways") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "unknown direction 'sideways'");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn outset_and_inset_honour_horizontal_and_vertical_flags() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let min = IVec3::ZERO;
    let max = IVec3::new(4, 2, 4);

    select(&mut service, min, max);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//outset 1").messages,
        vec!["Selection outset to (-1, -1, -1) - (5, 3, 5) (245 blocks)"]
    );

    select(&mut service, min, max);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//inset 1").messages,
        vec!["Selection inset to (1, 1, 1) - (3, 1, 3) (9 blocks)"]
    );

    select(&mut service, min, max);
    exec_ok(&mut service, &mut world, "//outset -h 2");
    assert_bounds(&service, IVec3::new(-2, 0, -2), IVec3::new(6, 2, 6));

    select(&mut service, min, max);
    exec_ok(&mut service, &mut world, "//outset -v 2");
    assert_bounds(&service, IVec3::new(0, -2, 0), IVec3::new(4, 4, 4));

    select(&mut service, min, max);
    exec_ok(&mut service, &mut world, "//inset -h 1");
    assert_bounds(&service, IVec3::new(1, 0, 1), IVec3::new(3, 2, 3));

    select(&mut service, min, max);
    exec_ok(&mut service, &mut world, "//outset -hv 1");
    assert_bounds(&service, IVec3::new(-1, -1, -1), IVec3::new(5, 3, 5));
}

#[test]
fn outset_rejects_negative_and_missing_amounts() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::new(2, 2, 2));

    for command in ["//outset -1", "//inset -1", "//outset x"] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::Usage(message)) => {
                assert!(
                    message.ends_with("[-hv] <amount>"),
                    "{command} produced {message:?}"
                );
            }
            other => panic!("{command} should be a usage error, got {other:?}"),
        }
    }
    match exec(&mut service, &mut world, "//outset -h") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//outset [-hv] <amount>");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn shift_moves_the_selection_in_all_six_directions() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let min = IVec3::ZERO;
    let max = IVec3::new(4, 2, 4);

    let cases = [
        ("north", IVec3::new(0, 0, -2), IVec3::new(4, 2, 2)),
        ("south", IVec3::new(0, 0, 2), IVec3::new(4, 2, 6)),
        ("east", IVec3::new(2, 0, 0), IVec3::new(6, 2, 4)),
        ("west", IVec3::new(-2, 0, 0), IVec3::new(2, 2, 4)),
        ("up", IVec3::new(0, 2, 0), IVec3::new(4, 4, 4)),
        ("down", IVec3::new(0, -2, 0), IVec3::new(4, 0, 4)),
    ];
    for (direction, want_min, want_max) in cases {
        select(&mut service, min, max);
        exec_ok(&mut service, &mut world, &format!("//shift 2 {direction}"));
        assert_bounds(&service, want_min, want_max);
    }

    select(&mut service, min, max);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//shift 2 north").messages,
        vec!["Selection shifted to (0, 0, -2) - (4, 2, 2) (75 blocks)"]
    );
}

#[test]
fn shift_uses_the_player_facing_when_no_direction_is_given() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    for (yaw, want_min) in [
        (0.0, IVec3::new(0, 0, 1)),
        (90.0, IVec3::new(-1, 0, 0)),
        (180.0, IVec3::new(0, 0, -1)),
        (270.0, IVec3::new(1, 0, 0)),
    ] {
        select(&mut service, IVec3::ZERO, IVec3::new(2, 2, 2));
        service.set_player_facing("alice", yaw);
        exec_ok(&mut service, &mut world, "//shift 1");
        assert_eq!(
            service.selection("alice").expect("selection").min(),
            want_min,
            "yaw {yaw} should pick a matching horizontal direction"
        );
    }
}

#[test]
fn shift_reports_missing_amount_direction_or_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    match exec(&mut service, &mut world, "//shift") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//shift <amount> [direction]");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
    match exec(&mut service, &mut world, "//shift 1") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//shift <amount> [direction]");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }

    select(&mut service, IVec3::ZERO, IVec3::new(2, 2, 2));
    match exec(&mut service, &mut world, "//shift 1 sideways") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "unknown direction 'sideways'");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn geometry_commands_require_a_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.on_disconnect("alice");

    for command in [
        "//size",
        "//count",
        "//distr",
        "//expand 1",
        "//shift 1 north",
        "//outset 1",
        "//inset 1",
    ] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::NoSelection) => {}
            other => panic!("{command} should need a selection, got {other:?}"),
        }
    }

    assert_eq!(
        exec_ok(&mut service, &mut world, "//desel").messages,
        vec!["Selection cleared"]
    );
}

#[test]
fn pos_commands_accept_commas_and_the_stored_player_pose() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.set_player_pose("alice", IVec3::new(1, 2, 3));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos1").messages,
        vec!["Position 1 set to (1, 2, 3)"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos2 4,5,6").messages,
        vec!["Position 2 set to (4, 5, 6)"]
    );
    assert_bounds(&service, IVec3::new(1, 2, 3), IVec3::new(4, 5, 6));

    match exec(&mut service, &mut world, "//pos1 1 2") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "coordinates x y z");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn sphere_set_only_changes_cells_inside_the_sphere() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let bounds = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &bounds);
    service.set_selection("alice", bounds.with_shape(SelectionShape::Sphere));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//set stone").messages,
        vec!["19 blocks changed"]
    );
    assert!(common::is_filled(&world, IVec3::new(1, 1, 1)));
    assert!(
        !common::is_filled(&world, IVec3::ZERO),
        "the sphere's corner stays outside the edit"
    );
}
