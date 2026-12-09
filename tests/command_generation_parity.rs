//! Generation command family: shapes, hollow variants and expression shapes.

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

fn seed(world: &mut MemoryWorld, min: IVec3, max: IVec3) {
    common::fill_air(world, &common::selection(min, max));
}

fn state(world: &MemoryWorld, pos: IVec3) -> String {
    world
        .block_state(pos)
        .unwrap_or_else(|| "minecraft:air".to_owned())
}

#[test]
fn sphere_places_an_ellipsoid_around_the_player() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::splat(2));
    service.set_player_pose("alice", IVec3::ZERO);

    let response = exec_ok(&mut service, &mut world, "//sphere minecraft:stone 1");
    assert_eq!(response.blocks_changed, 7, "radius 1 is centre + six faces");

    assert_eq!(state(&world, IVec3::ZERO), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 1, 1)), "minecraft:air");
}

#[test]
fn hollow_sphere_keeps_only_the_shell() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//hsphere minecraft:stone 2");

    assert_eq!(state(&world, IVec3::new(2, 0, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:air");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
}

#[test]
fn cylinder_and_hollow_cylinder_respect_radius_and_height() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    service.set_player_pose("alice", IVec3::ZERO);

    let response = exec_ok(&mut service, &mut world, "//cyl minecraft:stone 1 3");
    assert_eq!(response.blocks_changed, 15, "5 cells on each of 3 layers");
    assert_eq!(state(&world, IVec3::new(0, 2, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 0, 1)), "minecraft:air");

    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    exec_ok(&mut service, &mut world, "//hcyl minecraft:stone 2 2");
    assert_eq!(state(&world, IVec3::new(2, 0, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
}

#[test]
fn cone_and_pyramid_taper_to_a_point() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(4));
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//cone minecraft:stone 2 3");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(2, 0, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(0, 2, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(2, 2, 0)), "minecraft:air");

    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(4));
    exec_ok(&mut service, &mut world, "//pyramid minecraft:stone 2");
    assert_eq!(state(&world, IVec3::new(2, 0, 2)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(0, 2, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 1, 0)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(2, 1, 0)), "minecraft:air");
}

#[test]
fn generate_evaluates_the_expression_over_the_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::ZERO, IVec3::new(2, 2, 2));
    service.set_player_pose("alice", IVec3::ZERO);
    service.set_selection("alice", common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)));

    let response = exec_ok(&mut service, &mut world, "//gen minecraft:stone x == 0");
    assert_eq!(response.blocks_changed, 9, "one plane of the 3x3x3 box");
    assert_eq!(state(&world, IVec3::new(0, 1, 1)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 1, 1)), "minecraft:air");
}

#[test]
fn generate_uses_the_selection_centre_with_c() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::ZERO, IVec3::new(2, 2, 2));
    service.set_player_pose("alice", IVec3::new(9, 9, 9));
    service.set_selection("alice", common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)));

    exec_ok(
        &mut service,
        &mut world,
        "//generate minecraft:stone -c x == 0",
    );
    assert_eq!(state(&world, IVec3::new(1, 1, 1)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
}

#[test]
fn generation_rejects_bad_radii_and_unknown_flags() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.set_player_pose("alice", IVec3::ZERO);

    assert!(exec(&mut service, &mut world, "//sphere stone 0").is_err());
    assert!(exec(&mut service, &mut world, "//sphere -z stone 1").is_err());
    assert!(exec(&mut service, &mut world, "//cyl stone 1 0").is_err());
    assert!(exec(&mut service, &mut world, "//pyramid stone 0").is_err());
}
