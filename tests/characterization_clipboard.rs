//! Characterization tests for the current clipboard command surface.
//!
//! Pins copy/cut/paste flag handling, exact feedback, anchor fields, clipboard
//! transforms and the schematic/module round-trips the command layer uses.

mod common;

use glam::IVec3;
use sunrise_worldedit::modules::encode_module_compressed;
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

fn read_clipboard(service: &WorldEditService) -> Clipboard {
    service
        .sessions
        .clipboard("alice")
        .cloned()
        .expect("clipboard")
}

fn name_at(world: &MemoryWorld, pos: IVec3) -> Option<String> {
    world
        .block_state(pos)
        .map(|state| common::state_name(&state).to_owned())
}

#[test]
fn copy_reports_the_volume_and_records_origin_source_min_and_tags() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 65, 11));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    assert_eq!(
        exec_ok(&mut service, &mut world, "//copy").messages,
        vec!["Copied 8 blocks"]
    );

    let clipboard = read_clipboard(&service);
    assert_eq!(clipboard.origin, selection.min());
    assert_eq!(clipboard.source_min, selection.min());
    assert_eq!(clipboard.world_id, common::WORLD);
    assert_eq!(clipboard.selection, Some(selection));
    assert_eq!(clipboard.block.size, IVec3::new(2, 2, 2));
    assert_eq!(clipboard.block.name, "clipboard");
    assert_eq!(
        clipboard.block.tags["worldedit.origin"], "10,64,10",
        "the clipboard records the placement anchor"
    );
    assert_eq!(clipboard.block.tags["worldedit.source_min"], "10,64,10");
    assert_eq!(clipboard.block.tags["worldedit.world"], common::WORLD);
}

#[test]
fn copy_uses_the_player_position_as_origin_when_one_is_known() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());
    service.set_player_pose("alice", IVec3::new(5, 64, 5));

    exec_ok(&mut service, &mut world, "//copy");
    let clipboard = read_clipboard(&service);
    assert_eq!(clipboard.origin, IVec3::new(5, 64, 5));
    assert_eq!(clipboard.source_min, selection.min());
    assert_eq!(clipboard.block.tags["worldedit.origin"], "5,64,5");
    assert_eq!(clipboard.block.tags["worldedit.source_min"], "10,64,10");
}

#[test]
fn paste_uses_destination_minus_origin_plus_source_min() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    service.set_selection("alice", selection.clone());
    service.set_player_pose("alice", IVec3::new(5, 64, 5));
    exec_ok(&mut service, &mut world, "//copy");

    // Offset = destination - origin + source_min = 20 - 5 + 10 = 25.
    let destination = IVec3::new(25, 64, 25);
    common::fill_air(&mut world, &common::selection(destination, destination));
    service.set_player_pose("alice", IVec3::new(20, 64, 20));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(
        name_at(&world, destination).as_deref(),
        Some("minecraft:stone")
    );
}

#[test]
fn cut_reports_the_edit_then_the_cut_and_empties_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 1), "minecraft:dirt");
    service.set_selection("alice", selection.clone());

    let response = exec_ok(&mut service, &mut world, "//cut");
    assert_eq!(
        response.messages,
        vec!["2 blocks changed", "Cut 4 blocks"],
        "//cut replies with the edit count before the clipboard summary"
    );
    assert_eq!(response.blocks_changed, 2);
    assert!(!common::is_filled(&world, IVec3::ZERO));
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 1)));
    assert_eq!(read_clipboard(&service).block.size, IVec3::new(2, 1, 2));
}

#[test]
fn copy_entity_and_biome_flags_are_accepted_and_reported_once() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world, &common::selection(IVec3::ZERO, IVec3::ZERO));
    world.put_biome(IVec3::ZERO, "minecraft:plains");

    assert_eq!(
        exec_ok(&mut service, &mut world, "//copy -e -b").messages,
        vec!["Copied 1 blocks"]
    );
    assert!(
        read_clipboard(&service).biomes.is_some(),
        "//copy -b stores a dense biome lattice"
    );
    match exec(&mut service, &mut world, "//copy -z") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//copy [-e] [-b] [-m <mask>]");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn cut_entity_flag_appends_the_same_note() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world, &common::selection(IVec3::ZERO, IVec3::ZERO));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//cut -e").messages,
        vec!["No blocks changed", "Cut 1 blocks"],
        "cutting an air cell reports no change but still installs the clipboard"
    );
}

#[test]
fn paste_ignore_air_keeps_the_destination_blocks() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    let destination = IVec3::new(20, 0, 0);
    common::fill_air(
        &mut world,
        &common::selection(destination, destination + IVec3::new(1, 0, 0)),
    );
    world.put(destination, "minecraft:dirt");
    world.put(destination + IVec3::new(1, 0, 0), "minecraft:dirt");
    service.set_player_pose("alice", destination);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -a").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(
        name_at(&world, destination).as_deref(),
        Some("minecraft:stone")
    );
    assert_eq!(
        name_at(&world, destination + IVec3::new(1, 0, 0)).as_deref(),
        Some("minecraft:dirt")
    );
}

#[test]
fn paste_at_origin_ignores_the_current_player_position() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let source = IVec3::new(10, 64, 10);
    let selection = common::selection(source, source);
    common::fill_air(&mut world, &selection);
    world.put(source, "minecraft:stone");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    service.set_player_pose("alice", IVec3::new(30, 64, 30));
    world.put(source, "minecraft:air");
    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -o").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(name_at(&world, source).as_deref(), Some("minecraft:stone"));
    assert!(!common::is_filled(&world, IVec3::new(30, 64, 30)));
}

#[test]
fn paste_select_after_installs_the_pasted_bounds() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 11), "minecraft:dirt");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    let destination = IVec3::new(40, 64, 40);
    common::fill_air(
        &mut world,
        &common::selection(destination, destination + IVec3::new(1, 1, 1)),
    );
    service.set_player_pose("alice", destination);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -s").messages,
        vec!["2 blocks changed"]
    );
    let pasted = service.selection("alice").expect("selection").clone();
    assert_eq!(pasted.min(), destination);
    assert_eq!(pasted.max(), destination + IVec3::new(1, 0, 1));
}

#[test]
fn paste_preview_reports_the_cell_count_and_writes_nothing() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    let destination = IVec3::new(50, 64, 50);
    common::fill_air(
        &mut world,
        &common::selection(destination, destination + IVec3::new(1, 0, 0)),
    );
    service.set_player_pose("alice", destination);

    let response = exec_ok(&mut service, &mut world, "//paste -n");
    assert_eq!(response.messages, vec!["Preview: 2 blocks"]);
    assert_eq!(response.blocks_changed, 0);
    assert!(!common::is_filled(&world, destination));
    let preview = service.selection("alice").expect("selection").clone();
    assert_eq!(preview.min(), destination);
    assert_eq!(preview.max(), destination + IVec3::new(1, 0, 0));
}

#[test]
fn paste_v_includes_structure_void() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 64, 10));
    world.put(IVec3::new(10, 64, 10), "minecraft:structure_void");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    let destination = IVec3::new(70, 64, 70);
    common::fill_air(&mut world, &common::selection(destination, destination));
    service.set_player_pose("alice", destination);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste").messages,
        vec!["No blocks changed"]
    );
    assert!(!common::is_filled(&world, destination));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -v").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(
        name_at(&world, destination).as_deref(),
        Some("minecraft:structure_void")
    );
}

#[test]
fn paste_source_mask_accepts_attached_and_split_forms() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 10), "minecraft:dirt");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    let first = IVec3::new(60, 64, 60);
    common::fill_air(
        &mut world,
        &common::selection(first, first + IVec3::new(1, 0, 0)),
    );
    service.set_player_pose("alice", first);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -m stone").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(name_at(&world, first).as_deref(), Some("minecraft:stone"));
    assert!(!common::is_filled(&world, first + IVec3::new(1, 0, 0)));

    let second = IVec3::new(70, 64, 70);
    common::fill_air(
        &mut world,
        &common::selection(second, second + IVec3::new(1, 0, 0)),
    );
    service.set_player_pose("alice", second);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -mstone").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(name_at(&world, second).as_deref(), Some("minecraft:stone"));
    assert!(!common::is_filled(&world, second + IVec3::new(1, 0, 0)));
}

#[test]
fn paste_rejects_missing_mask_or_unknown_flags() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::ZERO);
    exec_ok(&mut service, &mut world, "//copy");

    match exec(&mut service, &mut world, "//paste -m") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(
                message,
                "//paste [-a] [-b] [-e] [-o] [-s] [-n] [-v] [-m <mask>]"
            );
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
    match exec(&mut service, &mut world, "//paste -q") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(
                message,
                "unknown //paste argument '-q'; usage: //paste [-a] [-b] [-e] [-o] [-s] [-n] [-v] [-m <mask>]"
            );
        }
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn rotate_y_transforms_states_and_reanchors_source_min() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    world.put(
        IVec3::new(10, 64, 10),
        "minecraft:oak_stairs[facing=north,half=bottom,shape=inner_left]",
    );
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    assert_eq!(
        exec_ok(&mut service, &mut world, "//rotate 90").messages,
        vec!["Clipboard rotated by 90 degrees"]
    );
    let clipboard = read_clipboard(&service);
    assert_eq!(clipboard.source_min, IVec3::new(9, 64, 10));
    assert_eq!(clipboard.block.size, IVec3::new(2, 1, 2));
    assert_eq!(
        clipboard.block.state_at(IVec3::new(1, 0, 0)),
        Some("minecraft:oak_stairs[facing=east,half=bottom,shape=inner_left]")
    );
}

#[test]
fn rotate_x_and_z_move_the_cells_not_just_the_state() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 65, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(10, 65, 10), "minecraft:dirt");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    assert_eq!(
        exec_ok(&mut service, &mut world, "//rotate 0 90 0").messages,
        vec!["Clipboard rotated by 0 degrees"]
    );
    let clipboard = read_clipboard(&service);
    assert_eq!(clipboard.source_min, IVec3::new(10, 64, 10));
    assert_eq!(clipboard.block.size, IVec3::new(1, 1, 2));
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(0, 0, 1))
            .map(common::state_name),
        Some("minecraft:dirt"),
        "X90 sends the top cell along +z"
    );

    exec_ok(&mut service, &mut world, "//copy");
    assert_eq!(
        exec_ok(&mut service, &mut world, "//rotate 0 0 90").messages,
        vec!["Clipboard rotated by 0 degrees"]
    );
    let clipboard = read_clipboard(&service);
    assert_eq!(clipboard.source_min, IVec3::new(9, 64, 10));
    assert_eq!(clipboard.block.size, IVec3::new(2, 1, 1));
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::ZERO)
            .map(common::state_name),
        Some("minecraft:dirt"),
        "Z90 sends the top cell along -x and re-anchors the structure"
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(1, 0, 0))
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn rotate_rejects_invalid_angles_and_missing_clipboard() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    match exec(&mut service, &mut world, "//rotate 90") {
        Err(WorldEditError::NoClipboard) => {}
        other => panic!("expected NoClipboard, got {other:?}"),
    }
    select(&mut service, IVec3::ZERO, IVec3::ZERO);
    for command in ["//rotate", "//rotate 45", "//rotate 90 0 45"] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::Usage(message)) => {
                assert_eq!(message, "//rotate <y> [x] [z] (multiples of 90)");
            }
            other => panic!("{command} should be a usage error, got {other:?}"),
        }
    }
}

#[test]
fn flip_six_directions_report_their_axis_and_mirror_the_state() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(
        IVec3::new(10, 64, 10),
        "minecraft:oak_stairs[facing=east,half=bottom,shape=inner_left]",
    );
    service.set_selection("alice", selection.clone());

    let cases = [
        (
            "north",
            "Clipboard flipped north-south",
            "minecraft:oak_stairs[facing=west,half=bottom,shape=inner_right]",
        ),
        (
            "south",
            "Clipboard flipped north-south",
            "minecraft:oak_stairs[facing=west,half=bottom,shape=inner_right]",
        ),
        (
            "east",
            "Clipboard flipped east-west",
            "minecraft:oak_stairs[facing=east,half=bottom,shape=inner_right]",
        ),
        (
            "west",
            "Clipboard flipped east-west",
            "minecraft:oak_stairs[facing=east,half=bottom,shape=inner_right]",
        ),
        (
            "up",
            "Clipboard flipped up-down",
            "minecraft:oak_stairs[facing=east,half=top,shape=inner_left]",
        ),
        (
            "down",
            "Clipboard flipped up-down",
            "minecraft:oak_stairs[facing=east,half=top,shape=inner_left]",
        ),
    ];
    for (direction, message, state) in cases {
        exec_ok(&mut service, &mut world, "//copy");
        assert_eq!(
            exec_ok(&mut service, &mut world, &format!("//flip {direction}")).messages,
            vec![message],
            "direction {direction}"
        );
        let clipboard = read_clipboard(&service);
        assert_eq!(
            clipboard.source_min,
            selection.min(),
            "direction {direction}"
        );
        assert_eq!(
            clipboard.block.state_at(IVec3::ZERO),
            Some(state),
            "direction {direction}"
        );
    }
}

#[test]
fn flip_mirrors_cell_positions_and_reanchors() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 10), "minecraft:dirt");
    service.set_selection("alice", selection.clone());
    exec_ok(&mut service, &mut world, "//copy");

    assert_eq!(
        exec_ok(&mut service, &mut world, "//flip north").messages,
        vec!["Clipboard flipped north-south"]
    );
    let clipboard = read_clipboard(&service);
    assert_eq!(clipboard.source_min, IVec3::new(9, 64, 10));
    assert_eq!(clipboard.block.size, IVec3::new(2, 1, 1));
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
            .state_at(IVec3::new(1, 0, 0))
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn flip_defaults_to_the_player_facing_and_rejects_bad_directions() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world, &common::selection(IVec3::ZERO, IVec3::ZERO));

    exec_ok(&mut service, &mut world, "//copy");
    service.set_player_facing("alice", 90.0);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//flip").messages,
        vec!["Clipboard flipped east-west"]
    );

    match exec(&mut service, &mut world, "//flip sideways") {
        Err(WorldEditError::Usage(message)) => {
            assert_eq!(message, "//flip [north|south|east|west|up|down]");
        }
        other => panic!("expected a usage error, got {other:?}"),
    }

    service.on_disconnect("alice");
    match exec(&mut service, &mut world, "//flip north") {
        Err(WorldEditError::NoClipboard) => {}
        other => panic!("expected NoClipboard, got {other:?}"),
    }
}

#[test]
fn copy_and_paste_require_selection_and_clipboard() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    match exec(&mut service, &mut world, "//copy") {
        Err(WorldEditError::NoSelection) => {}
        other => panic!("expected NoSelection, got {other:?}"),
    }
    match exec(&mut service, &mut world, "//paste") {
        Err(WorldEditError::NoClipboard) => {}
        other => panic!("expected NoClipboard, got {other:?}"),
    }
}

#[test]
fn schematic_commands_emit_exact_messages_and_install_a_zero_anchored_clipboard() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    service.set_selection("alice", selection.clone());

    let path = service.modules.schematic_path("test");
    assert_eq!(
        exec_ok(&mut service, &mut world, "//schem save test").messages,
        vec![format!("Saved schematic 'test' to {}", path.display())]
    );
    assert!(path.exists());

    assert_eq!(
        exec_ok(&mut service, &mut world, "//schem list").messages,
        vec!["Schematics: test"]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//schem load test").messages,
        vec!["Loaded schematic 'test' (2 blocks)"]
    );
    let clipboard = read_clipboard(&service);
    assert_eq!(clipboard.block.name, "test");
    assert_eq!(clipboard.origin, IVec3::ZERO);
    assert_eq!(clipboard.source_min, IVec3::ZERO);
    assert_eq!(clipboard.world_id, common::WORLD);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//schem delete test").messages,
        vec!["Deleted schematic 'test'"]
    );
    match exec(&mut service, &mut world, "//schem load test") {
        Err(WorldEditError::NotFound(name)) => assert_eq!(name, "test"),
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn schematic_subcommands_report_usage_and_empty_or_missing_names() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//schem list").messages,
        vec!["No schematics"]
    );
    for (command, usage) in [
        ("//schem", "//schem <save|load|list|delete|formats|share>"),
        ("//schem save", "//schem save [-f] <filename> [format]"),
        ("//schem load", "//schem load <schematic> [format]"),
        ("//schem delete", "//schem delete <name>"),
    ] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::Usage(message)) => assert_eq!(message, usage),
            other => panic!("{command} should be a usage error, got {other:?}"),
        }
    }
    match exec(&mut service, &mut world, "//schem delete ghost") {
        Err(WorldEditError::NotFound(name)) => assert_eq!(name, "ghost"),
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[test]
fn swez_module_round_trip_keeps_states_entities_and_magic() {
    let mut module = ModularBlock::new("packed", IVec3::new(2, 1, 1));
    module
        .set_state(IVec3::ZERO, "minecraft:stone")
        .expect("set stone");
    module
        .set_state(IVec3::new(1, 0, 0), "minecraft:chest[facing=north]")
        .expect("set chest");
    module.set_block_entity(
        IVec3::new(1, 0, 0),
        common::chest_nbt(IVec3::new(1, 0, 0), "loot"),
    );

    let bytes = encode_module_compressed(&module).expect("encode SWEZ");
    assert_eq!(&bytes[..4], b"SWEZ", "compressed module magic");
    assert_eq!(
        u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        sunrise_worldedit::modules::FORMAT_VERSION
    );

    let decoded = decode_module(&bytes).expect("decode SWEZ");
    assert_eq!(decoded, module);
    assert_eq!(decoded.block_entities.len(), 1);
    assert_eq!(
        common::nbt_get_str(&decoded.block_entities[0].1, "id").as_deref(),
        Some("minecraft:chest")
    );
}
