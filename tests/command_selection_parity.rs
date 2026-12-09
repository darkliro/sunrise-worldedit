//! Selection-family parity tests: `//pos`, `//hpos*`, `//chunk`, `//trim`,
//! `//sel`, `//size -c`, `//distr` flags and their completion.
//!
//! These use the public `WorldEditService` surface and `MemoryWorld`, so they
//! pin observable behaviour (selection bounds, feedback and typed errors), not
//! command internals.

mod common;

use glam::IVec3;
use sunrise_worldedit::*;

const WORLD_MIN_Y: i32 = -64;
const WORLD_MAX_Y: i32 = 319;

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

fn assert_bounds(service: &WorldEditService, min: IVec3, max: IVec3) {
    let selection = service.selection("alice").expect("selection");
    assert_eq!(selection.min(), min, "selection minimum");
    assert_eq!(selection.max(), max, "selection maximum");
}

fn usage(error: WorldEditError) -> String {
    match error {
        WorldEditError::Usage(message) => message,
        other => panic!("expected a usage error, got {other:?}"),
    }
}

#[test]
fn pos_sets_one_or_both_corners_and_defaults_to_the_player_pose() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.set_player_pose("alice", IVec3::new(1, 2, 3));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos").messages,
        vec!["Position 1 set to (1, 2, 3)", "Position 2 set to (1, 2, 3)",]
    );
    assert_bounds(&service, IVec3::new(1, 2, 3), IVec3::new(1, 2, 3));

    exec_ok(&mut service, &mut world, "//pos 0,0,0 4,5,6");
    assert_bounds(&service, IVec3::ZERO, IVec3::new(4, 5, 6));

    // One group only moves the primary corner.
    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos 7 8 9").messages,
        vec!["Position 1 set to (7, 8, 9)"]
    );
    assert_bounds(&service, IVec3::new(4, 5, 6), IVec3::new(7, 8, 9));

    for command in ["//pos 1 2", "//pos 1 2 3 4", "//pos 1,2,3 4,5"] {
        assert_eq!(
            usage(exec(&mut service, &mut world, command).unwrap_err()),
            "//pos [pos1] [pos2...] [-s <selector>]",
            "{command}"
        );
    }
}

#[test]
fn pos_selector_flag_sets_the_shape_and_rejects_unsupported_shapes() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos -s sphere").messages,
        vec!["Selection type: sphere"]
    );
    exec_ok(&mut service, &mut world, "//pos 0,0,0 2,2,2");
    let selection = service.selection("alice").expect("selection");
    assert_eq!(selection.shape, SelectionShape::Sphere);
    assert_eq!(selection.volume(), 19);

    // The attached spelling `-s<selector>` is accepted too.
    assert_eq!(
        exec_ok(&mut service, &mut world, "//pos -scuboid").messages,
        vec!["Selection type: cuboid (27 blocks)"]
    );

    let message = usage(exec(&mut service, &mut world, "//pos -s ellipsoid").unwrap_err());
    assert!(
        message.contains("'ellipsoid'") && message.contains("not supported"),
        "unexpected message: {message:?}"
    );
    // The failed selector must not retag the existing selection.
    assert_eq!(
        service.selection("alice").expect("selection").shape,
        SelectionShape::Cuboid
    );
}

#[test]
fn hpos_reports_the_missing_host_targeting_hook() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    for command in ["//hpos1", "//hpos2"] {
        match exec(&mut service, &mut world, command) {
            Err(WorldEditError::CapabilityUnavailable(message)) => {
                assert!(
                    message.contains("target_block") && message.contains("hpos"),
                    "{command}: {message:?}"
                );
            }
            other => panic!("{command} should need host targeting, got {other:?}"),
        }
    }
}

#[test]
fn chunk_selects_a_whole_column_with_block_or_chunk_coordinates() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.set_player_pose("alice", IVec3::new(17, 70, -1));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//chunk").messages,
        vec!["Selection set to chunk (1, -1)"]
    );
    assert_bounds(
        &service,
        IVec3::new(16, WORLD_MIN_Y, -16),
        IVec3::new(31, WORLD_MAX_Y, -1),
    );

    // `-c` reads the arguments as chunk coordinates, not block coordinates.
    exec_ok(&mut service, &mut world, "//chunk -c 2 3");
    assert_bounds(
        &service,
        IVec3::new(32, WORLD_MIN_Y, 48),
        IVec3::new(47, WORLD_MAX_Y, 63),
    );

    // Negative chunk coordinates stay coordinates, not flags.
    exec_ok(&mut service, &mut world, "//chunk -c -1,-2");
    assert_bounds(
        &service,
        IVec3::new(-16, WORLD_MIN_Y, -32),
        IVec3::new(-1, WORLD_MAX_Y, -17),
    );

    assert_eq!(
        usage(exec(&mut service, &mut world, "//chunk 1").unwrap_err()),
        "//chunk [-c] [-s] [x z]"
    );

    service.on_disconnect("alice");
    assert!(matches!(
        exec(&mut service, &mut world, "//chunk"),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn chunk_expand_covers_every_chunk_touched_by_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    select(&mut service, IVec3::new(-1, 0, -1), IVec3::new(17, 0, 17));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//chunk -s").messages,
        vec!["Selection expanded to chunks (-1, -1) - (1, 1)"]
    );
    assert_bounds(
        &service,
        IVec3::new(-16, WORLD_MIN_Y, -16),
        IVec3::new(31, WORLD_MAX_Y, 31),
    );
}

#[test]
fn trim_shrinks_to_matching_blocks_and_keeps_the_selection_without_matches() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    for x in 0..5 {
        world.put(IVec3::new(x, 0, 0), "minecraft:air");
    }
    world.put(IVec3::new(1, 0, 0), "minecraft:stone");
    world.put(IVec3::new(2, 0, 0), "minecraft:dirt");
    world.put(IVec3::new(3, 0, 0), "minecraft:stone");
    select(&mut service, IVec3::ZERO, IVec3::new(4, 0, 0));

    // Bounding box of the two stone blocks (the dirt between stays inside the
    // cuboid, as WorldEdit's trim does).
    exec_ok(&mut service, &mut world, "//trim stone");
    assert_bounds(&service, IVec3::new(1, 0, 0), IVec3::new(3, 0, 0));

    // Without a mask, air is the only excluded state.
    select(&mut service, IVec3::ZERO, IVec3::new(4, 0, 0));
    exec_ok(&mut service, &mut world, "//trim");
    assert_bounds(&service, IVec3::new(1, 0, 0), IVec3::new(3, 0, 0));

    select(&mut service, IVec3::ZERO, IVec3::new(4, 0, 0));
    assert_eq!(
        exec_ok(&mut service, &mut world, "//trim diamond_block").messages,
        vec!["No matching blocks in the selection"]
    );
    assert_bounds(&service, IVec3::ZERO, IVec3::new(4, 0, 0));

    assert_eq!(
        usage(exec(&mut service, &mut world, "//trim stone dirt").unwrap_err()),
        "//trim [mask]"
    );
}

#[test]
fn sel_lists_shapes_supports_default_and_names_unsupported_shapes() {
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
        exec_ok(&mut service, &mut world, "//sel -d").messages,
        vec!["Default selection type: cuboid"]
    );
    assert_eq!(
        service.sessions.shape("alice"),
        SelectionShape::Cuboid,
        "-d restores the default selector"
    );

    // Unknown names keep the historical usage text.
    assert_eq!(
        usage(exec(&mut service, &mut world, "//sel pyramid").unwrap_err()),
        "//sel [cuboid|sphere|cylinder]"
    );
    let message = usage(exec(&mut service, &mut world, "//sel ellipsoid").unwrap_err());
    assert!(
        message.contains("ellipsoid") && message.contains("not supported"),
        "unexpected message: {message:?}"
    );
}

#[test]
fn size_clipboard_mode_reports_the_clipboard_dimensions() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    match exec(&mut service, &mut world, "//size -c") {
        Err(WorldEditError::NoClipboard) => {}
        other => panic!("expected NoClipboard, got {other:?}"),
    }

    let block = ModularBlock::new("clipboard", IVec3::new(2, 3, 4));
    service.sessions.clipboards.insert(
        "alice".to_owned(),
        Clipboard::new(block, IVec3::ZERO, common::WORLD),
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//size -c").messages,
        vec!["Clipboard size: 2x3x4 (24 blocks)"]
    );

    select(&mut service, IVec3::new(-1, 2, 3), IVec3::new(2, 3, 5));
    assert_eq!(
        exec_ok(&mut service, &mut world, "//size").messages,
        vec!["Selection size: 4x2x3 (24 blocks)"]
    );
}

#[test]
fn distr_clipboard_source_mask_and_data_flags() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    for x in 0..3 {
        world.put(IVec3::new(x, 0, 0), "minecraft:air");
    }
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:stone");
    world.put(IVec3::new(2, 0, 0), "minecraft:dirt");
    select(&mut service, IVec3::ZERO, IVec3::new(2, 0, 0));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//distr -m stone").messages,
        vec!["100.0% minecraft:stone (2)"]
    );
    // `-d` is accepted; states already carry their properties.
    assert_eq!(
        exec_ok(&mut service, &mut world, "//distr -d -m stone").messages,
        vec!["100.0% minecraft:stone (2)"]
    );

    let mut block = ModularBlock::new("clipboard", IVec3::new(3, 1, 1));
    block
        .set_state(IVec3::ZERO, "minecraft:stone")
        .expect("state");
    block
        .set_state(IVec3::new(1, 0, 0), "minecraft:stone")
        .expect("state");
    block
        .set_state(IVec3::new(2, 0, 0), "minecraft:dirt")
        .expect("state");
    service.sessions.clipboards.insert(
        "alice".to_owned(),
        Clipboard::new(block, IVec3::ZERO, common::WORLD),
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//distr -c").messages,
        vec!["66.7% minecraft:stone (2)", "33.3% minecraft:dirt (1)",]
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//distr -c -m dirt").messages,
        vec!["100.0% minecraft:dirt (1)"]
    );

    assert_eq!(
        usage(exec(&mut service, &mut world, "//distr -z").unwrap_err()),
        "//distr [-c] [-d] [-p <page>] [-m <mask>]"
    );
}

#[test]
fn completion_offers_positions_shapes_flags_and_masks() {
    let (mut service, _dir) = service();
    service
        .positions
        .insert("alice".to_owned(), IVec3::new(5, 6, 7));

    assert_eq!(service.complete("alice", "//pos ", &AllowAll), ["5,6,7"]);
    assert_eq!(service.complete("alice", "//pos -", &AllowAll), ["-s"]);
    assert_eq!(
        service.complete("alice", "//pos -s ", &AllowAll),
        ["cuboid", "cylinder", "sphere"]
    );
    assert_eq!(
        service.complete("alice", "//chunk -", &AllowAll),
        ["-c", "-s"]
    );
    assert_eq!(service.complete("alice", "//chunk ", &AllowAll), ["5,7"]);
    assert_eq!(service.complete("alice", "//sel -", &AllowAll), ["-d"]);
    assert_eq!(
        service.complete("alice", "//sel ", &AllowAll),
        ["cuboid", "cylinder", "sphere"]
    );

    let masks = service.complete("alice", "//trim ", &AllowAll);
    assert!(masks.contains(&"#existing".to_owned()), "{masks:?}");
    let masks = service.complete("alice", "//distr -m ", &AllowAll);
    assert!(masks.contains(&"#solid".to_owned()), "{masks:?}");
    let flags = service.complete("alice", "//distr -", &AllowAll);
    assert_eq!(flags, ["-c", "-d", "-m", "-p"]);
}
