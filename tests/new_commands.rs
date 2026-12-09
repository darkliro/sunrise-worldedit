//! The command tree against an in-memory world: analysis, selection geometry,
//! shape commands, paste flags, schematics, the edit queue and world guards.

mod common;

use glam::{IVec3, Vec3};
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
    let result = service.execute("alice", command, &AllowAll, world, &mut sink);
    result.map(|mut response| {
        response.messages.extend(sink);
        response
    })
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

fn text(response: &CommandResponse) -> String {
    response.messages.join("\n")
}

struct NullParticles;

impl ParticleSink for NullParticles {
    fn particle(&mut self, _kind: &str, _pos: Vec3) {}
}

#[test]
fn size_count_and_distribution_report_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 2));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:stone");
    world.put(IVec3::new(2, 0, 0), "minecraft:dirt");
    service.set_selection("alice", selection);

    let size = text(&exec_ok(&mut service, &mut world, "//size"));
    assert!(size.contains("3x1x3"), "size message was {size:?}");
    assert!(
        size.contains("9"),
        "size message should hold the volume: {size:?}"
    );

    let count = text(&exec_ok(&mut service, &mut world, "//count stone"));
    assert!(
        count.contains("2"),
        "//count stone should report two blocks: {count:?}"
    );

    let distr = text(&exec_ok(&mut service, &mut world, "//distr"));
    assert!(distr.contains("minecraft:stone"), "distr was {distr:?}");
    assert!(distr.contains("minecraft:dirt"), "distr was {distr:?}");
    assert!(distr.contains("(2)"), "stone count missing: {distr:?}");
}

#[test]
fn shift_outset_and_inset_move_the_selection_geometry() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    select(&mut service, IVec3::ZERO, IVec3::new(4, 2, 4));
    exec_ok(&mut service, &mut world, "//shift 2 north");
    let shifted = service.selection("alice").expect("selection").clone();
    assert_eq!(shifted.min(), IVec3::new(0, 0, -2));
    assert_eq!(shifted.max(), IVec3::new(4, 2, 2));

    select(&mut service, IVec3::ZERO, IVec3::new(4, 2, 4));
    exec_ok(&mut service, &mut world, "//outset 1");
    let outset = service.selection("alice").expect("selection").clone();
    assert_eq!(outset.min(), IVec3::new(-1, -1, -1));
    assert_eq!(outset.max(), IVec3::new(5, 3, 5));

    select(&mut service, IVec3::ZERO, IVec3::new(4, 2, 4));
    exec_ok(&mut service, &mut world, "//inset 1");
    let inset = service.selection("alice").expect("selection").clone();
    assert_eq!(inset.min(), IVec3::new(1, 1, 1));
    assert_eq!(inset.max(), IVec3::new(3, 1, 3));

    select(&mut service, IVec3::ZERO, IVec3::new(4, 2, 4));
    exec_ok(&mut service, &mut world, "//outset -h 2");
    let horizontal = service.selection("alice").expect("selection").clone();
    assert_eq!(horizontal.min(), IVec3::new(-2, 0, -2), "only x and z grow");
    assert_eq!(horizontal.max(), IVec3::new(6, 2, 6));
}

#[test]
fn hollow_leaves_air_inside_and_stone_on_the_shell() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    exec_ok(&mut service, &mut world, "//hollow 1 stone");

    assert!(
        !common::is_filled(&world, IVec3::new(1, 1, 1)),
        "the interior must be air"
    );
    assert_eq!(
        common::filled_positions(&world, &selection).len(),
        26,
        "a 3x3x3 hollow shell holds 26 blocks"
    );
    assert_eq!(
        world
            .block_state(IVec3::ZERO)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn faces_builds_the_full_shell() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    exec_ok(&mut service, &mut world, "//faces stone");

    assert_eq!(common::filled_positions(&world, &selection).len(), 26);
    assert!(!common::is_filled(&world, IVec3::new(1, 1, 1)));
    assert!(common::is_filled(&world, IVec3::new(1, 0, 1)));
}

#[test]
fn overlay_places_the_pattern_on_the_surface() {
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

    exec_ok(&mut service, &mut world, "//overlay stone");

    for x in 0..=2 {
        for z in 0..=2 {
            assert_eq!(
                world
                    .block_state(IVec3::new(x, 1, z))
                    .as_deref()
                    .map(common::state_name),
                Some("minecraft:stone"),
                "the overlay belongs at y=1 above the dirt at ({x}, 0, {z})"
            );
            assert!(
                !common::is_filled(&world, IVec3::new(x, 2, z)),
                "the overlay must not fill the whole column"
            );
        }
    }
}

#[test]
fn stack_up_repeats_the_selection_and_updates_its_bounds() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    common::fill_air(&mut world, &selection);
    air(&mut world, IVec3::ZERO, IVec3::new(1, 2, 1));
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 1), "minecraft:dirt");
    service.set_selection("alice", selection);

    exec_ok(&mut service, &mut world, "//stack 2 up");

    assert_eq!(
        world
            .block_state(IVec3::new(0, 1, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert_eq!(
        world
            .block_state(IVec3::new(1, 2, 1))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    let stacked = service.selection("alice").expect("selection").clone();
    assert_eq!(stacked.min(), IVec3::ZERO);
    assert_eq!(stacked.max(), IVec3::new(1, 2, 1));
}

#[test]
fn move_east_clears_the_source_and_shifts_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    air(&mut world, IVec3::ZERO, IVec3::new(4, 0, 2));
    world.put(IVec3::ZERO, "minecraft:stone");
    select(&mut service, IVec3::ZERO, IVec3::new(1, 0, 1));

    exec_ok(&mut service, &mut world, "//move 2 east");

    assert!(
        !common::is_filled(&world, IVec3::ZERO),
        "the source cell must be emptied"
    );
    assert_eq!(
        world
            .block_state(IVec3::new(2, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
    let moved = service.selection("alice").expect("selection").clone();
    assert_eq!(moved.min(), IVec3::new(2, 0, 0));
    assert_eq!(moved.max(), IVec3::new(3, 0, 1));
}

#[test]
fn limit_rejects_a_large_selection_and_zero_disables_it() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    air(&mut world, IVec3::ZERO, IVec3::new(2, 2, 2));
    select(&mut service, IVec3::ZERO, IVec3::new(2, 2, 2));

    exec_ok(&mut service, &mut world, "//limit 4");
    assert_eq!(service.limit, Some(4));

    match exec(&mut service, &mut world, "//set stone") {
        Err(WorldEditError::LimitExceeded { volume, limit }) => {
            assert_eq!((volume, limit), (27, 4));
        }
        other => panic!("expected LimitExceeded, got {other:?}"),
    }
    assert!(
        !common::is_filled(&world, IVec3::ZERO),
        "a limited edit must not write"
    );

    exec_ok(&mut service, &mut world, "//limit 0");
    assert_eq!(service.limit, None);
    assert_eq!(service.engine.max_volume, None);

    exec_ok(&mut service, &mut world, "//set stone");
    assert!(common::is_filled(&world, IVec3::ZERO));
}

#[test]
fn fast_toggles_and_does_not_record_a_history_step() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    assert!(!service.fast);

    exec_ok(&mut service, &mut world, "//fast");
    assert!(service.fast);
    assert!(service.config.fast);
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 0);

    exec_ok(&mut service, &mut world, "//fast");
    assert!(!service.fast);
    assert!(!service.config.fast);
    assert_eq!(
        service.sessions.history_mut("alice").undo_len(),
        0,
        "toggling fast mode is not itself an undoable edit"
    );
}

#[test]
fn paste_at_origin_ignores_the_player_position() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    service.set_selection("alice", selection);

    exec_ok(&mut service, &mut world, "//copy");
    service.set_player_pose("alice", IVec3::new(30, 64, 30));
    world.put(IVec3::new(10, 64, 10), "minecraft:air");

    exec_ok(&mut service, &mut world, "//paste -o");

    assert_eq!(
        world
            .block_state(IVec3::new(10, 64, 10))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert!(
        !common::is_filled(&world, IVec3::new(30, 64, 30)),
        "at-origin paste must not use the current player position"
    );
}

#[test]
fn paste_select_after_updates_the_session_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 11), "minecraft:dirt");
    service.set_selection("alice", selection);

    exec_ok(&mut service, &mut world, "//copy");
    let destination = IVec3::new(40, 64, 40);
    air(&mut world, destination, destination + IVec3::new(1, 0, 1));
    service.set_player_pose("alice", destination);

    exec_ok(&mut service, &mut world, "//paste -s");

    let pasted = service.selection("alice").expect("selection").clone();
    assert_eq!(pasted.min(), IVec3::new(40, 64, 40));
    assert_eq!(pasted.max(), IVec3::new(41, 64, 41));
    assert!(common::is_filled(&world, IVec3::new(40, 64, 40)));
}

#[test]
fn paste_preview_writes_nothing_but_selects_the_target_bounds() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    service.set_selection("alice", selection);

    exec_ok(&mut service, &mut world, "//copy");
    let destination = IVec3::new(50, 64, 50);
    air(&mut world, destination, destination + IVec3::new(1, 0, 1));
    service.set_player_pose("alice", destination);

    let response = exec_ok(&mut service, &mut world, "//paste -n");
    assert!(
        text(&response).to_lowercase().contains("preview"),
        "messages: {:?}",
        response.messages
    );
    assert!(
        !common::is_filled(&world, destination),
        "preview must not write blocks"
    );
    let preview = service
        .selection("alice")
        .expect("preview selection")
        .clone();
    assert_eq!(preview.min(), IVec3::new(50, 64, 50));
    assert_eq!(preview.max(), IVec3::new(51, 64, 51));
}

#[test]
fn paste_source_mask_keeps_only_matching_clipboard_cells() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 10), "minecraft:dirt");
    service.set_selection("alice", selection);

    exec_ok(&mut service, &mut world, "//copy");
    let destination = IVec3::new(60, 64, 60);
    air(&mut world, destination, destination + IVec3::new(1, 0, 0));
    service.set_player_pose("alice", destination);

    exec_ok(&mut service, &mut world, "//paste -m stone");

    assert_eq!(
        world
            .block_state(destination)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert!(
        !common::is_filled(&world, destination + IVec3::new(1, 0, 0)),
        "the dirt source cell is filtered out"
    );
}

#[test]
fn paste_v_toggles_structure_void_inclusion() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 64, 10));
    world.put(IVec3::new(10, 64, 10), "minecraft:structure_void");
    service.set_selection("alice", selection);

    exec_ok(&mut service, &mut world, "//copy");
    let skipped = IVec3::new(70, 64, 70);
    air(&mut world, skipped, skipped);
    service.set_player_pose("alice", skipped);

    exec_ok(&mut service, &mut world, "//paste");
    assert!(
        !common::is_filled(&world, skipped),
        "the default paste skips structure void"
    );

    exec_ok(&mut service, &mut world, "//paste -v");
    assert_eq!(
        world
            .block_state(skipped)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:structure_void"),
        "-v includes structure void"
    );
}

#[test]
fn rotate_and_flip_commands_transform_the_clipboard() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 65, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(10, 65, 10), "minecraft:dirt");
    service.set_selection("alice", selection);
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//copy");
    exec_ok(&mut service, &mut world, "//rotate 0 90 0");

    {
        let clipboard = service.sessions.clipboard("alice").expect("clipboard");
        assert_eq!(
            clipboard.source_min,
            IVec3::new(10, -10, 64),
            "X90 rotates the pivot (10, 64, 10) to (10, -10, 64)"
        );
        assert_eq!(clipboard.block.size, IVec3::new(1, 1, 2));
        assert_eq!(
            clipboard
                .block
                .state_at(IVec3::new(0, 0, 1))
                .map(common::state_name),
            Some("minecraft:dirt"),
            "the top cell moves along +z"
        );
    }

    // Copy again, then flip up.
    exec_ok(&mut service, &mut world, "//copy");
    exec_ok(&mut service, &mut world, "//flip up");
    let clipboard = service.sessions.clipboard("alice").expect("clipboard");
    assert_eq!(
        clipboard.source_min,
        IVec3::new(10, -65, 10),
        "UpDown mirrors the pivot and re-anchors the structure minimum"
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::ZERO)
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(0, 1, 0))
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn schematic_commands_save_load_list_and_delete() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 1), "minecraft:dirt");
    service.set_selection("alice", selection);

    exec_ok(&mut service, &mut world, "//schem save test");
    assert!(
        service.modules.schematic_path("test").exists(),
        "//schem save writes a .schem file"
    );

    let listed = text(&exec_ok(&mut service, &mut world, "//schem list"));
    assert!(listed.contains("test"), "list was {listed:?}");

    exec_ok(&mut service, &mut world, "//schem load test");
    assert!(
        service.sessions.clipboard("alice").is_some(),
        "//schem load installs a clipboard"
    );

    exec_ok(&mut service, &mut world, "//schem delete test");
    assert!(
        !service
            .modules
            .list()
            .expect("list")
            .contains(&"test".to_owned())
    );
    match exec(&mut service, &mut world, "//schem load test") {
        Err(WorldEditError::NotFound(_)) => {}
        other => panic!("a deleted schematic should not load: {other:?}"),
    }
}

#[test]
fn queued_edits_drain_over_ticks_and_record_history() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.engine.budget_per_tick = 1;
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    let response = exec_ok(&mut service, &mut world, "//set stone");
    assert!(
        text(&response).contains("Queued"),
        "a job over budget should queue: {:?}",
        response.messages
    );
    assert_eq!(service.pending.len(), 1);
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 0);
    assert!(!common::is_filled(&world, IVec3::ZERO));

    let mut sink = NullParticles;
    let mut written = 0;
    for tick in 0..16 {
        written += service.tick_world(tick, &mut world, &mut sink);
        if service.pending.is_empty() {
            break;
        }
    }

    assert_eq!(written, 4, "every queued change is written exactly once");
    assert!(service.pending.is_empty(), "the queue drained");
    assert_eq!(common::filled_positions(&world, &selection).len(), 4);
    assert_eq!(
        service.sessions.history_mut("alice").undo_len(),
        1,
        "history is recorded when the queued job finishes"
    );
}

#[test]
fn undo_refuses_history_from_another_world() {
    let (mut service, _dir) = service();
    let mut world_a = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 1, 1));
    common::fill_air(&mut world_a, &selection);
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world_a, "//set stone");
    assert!(common::is_filled(&world_a, IVec3::ZERO));

    let mut world_b = MemoryWorld::new("test:other");
    common::fill_air(&mut world_b, &selection);
    match exec(&mut service, &mut world_b, "//undo") {
        Err(WorldEditError::NotFound(_)) => {}
        other => panic!("undo from another world should be refused: {other:?}"),
    }

    for pos in selection.iter() {
        assert_eq!(
            world_b.block_state(pos).as_deref().map(common::state_name),
            Some("minecraft:air"),
            "world B was modified at {pos} by a foreign undo"
        );
    }
}
