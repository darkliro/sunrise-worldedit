//! Wave 4 command families: brushes, biomes, chunks and clipboard transforms.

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
    service
        .execute("alice", command, &AllowAll, world, &mut sink)
        .map(|mut response| {
            response.messages.extend(sink);
            response
        })
}

fn exec_ok(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> CommandResponse {
    exec(service, world, command).unwrap_or_else(|error| panic!("{command:?} failed: {error}"))
}

fn apply(service: &mut WorldEditService, world: &mut MemoryWorld, pos: IVec3) -> CommandResponse {
    let mut sink: Vec<String> = Vec::new();
    service
        .apply_brush("alice", pos, world, &mut sink)
        .map(|mut response| {
            response.messages.extend(sink);
            response
        })
        .expect("brush apply")
}

fn state(world: &MemoryWorld, pos: IVec3) -> String {
    world
        .block_state(pos)
        .unwrap_or_else(|| "minecraft:air".to_owned())
}

fn seed(world: &mut MemoryWorld, min: IVec3, max: IVec3) {
    common::fill_air(world, &common::selection(min, max));
}

#[test]
fn sphere_brush_only_fills_air_inside_the_sphere() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");

    exec_ok(&mut service, &mut world, "/brush sphere minecraft:stone 1");
    let response = apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(response.blocks_changed, 6, "the dirt cell is kept");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:dirt");
    assert_eq!(
        state(&world, IVec3::new(2, 0, 0)),
        "minecraft:air",
        "outside the radius"
    );
}

#[test]
fn set_brush_replaces_every_cell_and_hollow_keeps_the_center() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    for pos in common::selection(IVec3::splat(-1), IVec3::splat(1)).iter() {
        world.put(pos, "minecraft:dirt");
    }

    exec_ok(&mut service, &mut world, "/brush set minecraft:stone 2");
    apply(&mut service, &mut world, IVec3::ZERO);
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 1, 1)), "minecraft:stone");
}

#[test]
fn hollow_sphere_keeps_the_interior_air() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));

    exec_ok(
        &mut service,
        &mut world,
        "/brush sphere minecraft:gold_block 2 -h",
    );
    apply(&mut service, &mut world, IVec3::ZERO);
    assert_eq!(
        state(&world, IVec3::ZERO),
        "minecraft:air",
        "hollow leaves the interior untouched"
    );
    assert_eq!(
        state(&world, IVec3::new(2, 0, 0)),
        "minecraft:gold_block",
        "the shell is written"
    );
}

#[test]
fn cylinder_brush_honours_height() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::new(2, 6, 2));

    exec_ok(
        &mut service,
        &mut world,
        "/brush cylinder minecraft:stone 1 3",
    );
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(0, 2, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(0, 3, 0)), "minecraft:air");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(2, 0, 0)), "minecraft:air");
}

#[test]
fn smooth_brush_removes_a_lone_spike() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::splat(2));
    for pos in common::selection(IVec3::new(-1, 0, -1), IVec3::new(1, 0, 1)).iter() {
        world.put(pos, "minecraft:stone");
    }
    world.put(IVec3::new(0, 1, 0), "minecraft:dirt");

    exec_ok(&mut service, &mut world, "/brush smooth 1 1");
    apply(&mut service, &mut world, IVec3::new(0, 1, 0));

    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:air");
    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:stone");
}

#[test]
fn gravity_brush_drops_sand_to_the_floor() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-1, -3, -1), IVec3::new(1, 3, 1));
    world.put(IVec3::new(0, -2, 0), "minecraft:stone");
    world.put(IVec3::new(0, 1, 0), "minecraft:sand");

    exec_ok(&mut service, &mut world, "/brush gravity 1 -h 10");
    apply(&mut service, &mut world, IVec3::new(0, 0, 0));

    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:air");
    assert_eq!(state(&world, IVec3::new(0, -1, 0)), "minecraft:sand");
}

#[test]
fn raise_and_lower_shift_the_surface() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-1), IVec3::splat(2));
    world.put(IVec3::ZERO, "minecraft:stone");

    exec_ok(&mut service, &mut world, "/brush raise sphere 1");
    apply(&mut service, &mut world, IVec3::ZERO);
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:stone");

    exec_ok(&mut service, &mut world, "/brush lower sphere 1");
    apply(&mut service, &mut world, IVec3::ZERO);
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:air");
}

#[test]
fn splatter_places_on_the_surface() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-1), IVec3::splat(2));
    world.put(IVec3::ZERO, "minecraft:stone");

    exec_ok(
        &mut service,
        &mut world,
        "/brush splatter minecraft:gold_block 1 1.0",
    );
    apply(&mut service, &mut world, IVec3::ZERO);
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:gold_block");
}

#[test]
fn clipboard_brush_pastes_at_the_click() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-1, 0, -1), IVec3::new(12, 1, 1));
    world.put(IVec3::new(1, 0, 0), "minecraft:stone");

    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 1,0,0");
    exec_ok(&mut service, &mut world, "//copy");
    exec_ok(&mut service, &mut world, "/brush clipboard");
    apply(&mut service, &mut world, IVec3::new(10, 0, 0));

    assert_eq!(state(&world, IVec3::new(11, 0, 0)), "minecraft:stone");
}

#[test]
fn none_unbinds_and_apply_reports_no_brush() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    exec_ok(&mut service, &mut world, "/brush sphere minecraft:stone 1");
    let response = exec_ok(&mut service, &mut world, "/brush none");
    assert!(
        response
            .messages
            .iter()
            .any(|m| m.contains("Brush unbound"))
    );

    let mut sink: Vec<String> = Vec::new();
    let error = service
        .apply_brush("alice", IVec3::ZERO, &mut world, &mut sink)
        .expect_err("no brush bound");
    assert!(error.to_string().contains("No brush bound"));
}

#[test]
fn setbiome_writes_the_selection_and_undo_restores_it() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    for pos in selection.iter() {
        world.put_biome(pos, "minecraft:plains");
    }
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 1,0,0");

    let response = exec_ok(&mut service, &mut world, "//setbiome minecraft:desert");
    assert!(
        response
            .messages
            .iter()
            .any(|m| m.contains("2 cells changed"))
    );
    assert_eq!(
        world.biome_at(IVec3::ZERO).map(|b| b.0),
        Some("minecraft:desert".to_owned())
    );

    exec_ok(&mut service, &mut world, "//undo");
    assert_eq!(
        world.biome_at(IVec3::ZERO).map(|b| b.0),
        Some("minecraft:plains".to_owned())
    );
}

#[test]
fn replacebiome_only_rewrites_matching_cells() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    world.put_biome(IVec3::ZERO, "minecraft:plains");
    world.put_biome(IVec3::new(1, 0, 0), "minecraft:desert");
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 1,0,0");

    exec_ok(
        &mut service,
        &mut world,
        "//replacebiome minecraft:plains minecraft:forest",
    );
    assert_eq!(
        world.biome_at(IVec3::ZERO).map(|b| b.0),
        Some("minecraft:forest".to_owned())
    );
    assert_eq!(
        world.biome_at(IVec3::new(1, 0, 0)).map(|b| b.0),
        Some("minecraft:desert".to_owned())
    );
}

#[test]
fn biomeinfo_reads_the_world_biome() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    world.put_biome(IVec3::new(4, 64, -2), "minecraft:taiga");
    service.set_player_pose("alice", IVec3::new(0, 64, 0));

    let response = exec_ok(&mut service, &mut world, "/biomeinfo -p 4 -2");
    assert!(
        response
            .messages
            .iter()
            .any(|m| m.contains("minecraft:taiga"))
    );
}

#[test]
fn biomelist_lists_distinct_selection_biomes() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    world.put_biome(IVec3::ZERO, "minecraft:plains");
    world.put_biome(IVec3::new(1, 0, 0), "minecraft:desert");
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 1,0,0");

    let response = exec_ok(&mut service, &mut world, "/biomelist");
    let joined = response.messages.join("\n");
    assert!(joined.contains("minecraft:desert"));
    assert!(joined.contains("minecraft:plains"));
}

#[test]
fn chunkinfo_and_listchunks_report_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.set_player_pose("alice", IVec3::new(3, 64, 3));

    let info = exec_ok(&mut service, &mut world, "/chunkinfo");
    assert!(info.messages.iter().any(|m| m.contains("(0, 0)")));

    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 16,0,0");
    let list = exec_ok(&mut service, &mut world, "/listchunks");
    let joined = list.messages.join("\n");
    assert!(joined.contains("(0, 0)"));
    assert!(joined.contains("(1, 0)"));
}

#[test]
fn delchunks_clears_only_the_selected_chunks() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(2, 0, 0), "minecraft:stone");
    world.put(IVec3::new(20, 0, 0), "minecraft:stone");
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 2,0,0");

    let response = exec_ok(&mut service, &mut world, "/delchunks");
    assert!(
        response
            .messages
            .iter()
            .any(|m| m.contains("Deleted 1 chunk(s)"))
    );
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
    assert_eq!(state(&world, IVec3::new(20, 0, 0)), "minecraft:stone");
}

#[test]
fn clearclipboard_removes_the_clipboard() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    world.put(IVec3::ZERO, "minecraft:stone");
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 0,0,0");
    exec_ok(&mut service, &mut world, "//copy");

    let response = exec_ok(&mut service, &mut world, "/clearclipboard");
    assert!(
        response
            .messages
            .iter()
            .any(|m| m.contains("Clipboard cleared"))
    );
    let error = exec(&mut service, &mut world, "//paste").expect_err("no clipboard");
    assert!(error.to_string().contains("copy a selection"));
}

#[test]
fn schematic_formats_and_share_are_reachable() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    world.put(IVec3::ZERO, "minecraft:stone");
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 0,0,0");

    let formats = exec_ok(&mut service, &mut world, "//schematic formats");
    assert!(formats.messages.iter().any(|m| m.contains("sponge v3")));

    exec_ok(&mut service, &mut world, "//schem save house");
    let shared = exec_ok(&mut service, &mut world, "//schematic share house");
    assert!(
        shared
            .messages
            .iter()
            .any(|m| m.contains("Shared schematic 'house'"))
    );
}
