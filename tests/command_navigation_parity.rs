//! Navigation parity: `/unstuck`, `/ascend`, `/descend`, `/ceil`, `/thru`,
//! `/jumpto` and `/up` against `MemoryWorld` poses and blocks.

mod common;

use glam::{IVec3, Vec3};
use sunrise_worldedit::command::completion::complete;
use sunrise_worldedit::command::registry;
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

fn pose(world: &MemoryWorld) -> PlayerPose {
    world
        .player_pose("alice")
        .expect("navigation should have set a pose")
}

fn set_pose(world: &mut MemoryWorld, x: f32, y: f32, z: f32, yaw: f32, pitch: f32) {
    world.set_player_pose(
        "alice",
        PlayerPose {
            pos: Vec3::new(x, y, z),
            yaw,
            pitch,
        },
    );
}

fn air(world: &mut MemoryWorld, min: IVec3, max: IVec3) {
    common::fill_air(world, &common::selection(min, max));
}

fn put_column(world: &mut MemoryWorld, x: i32, z: i32, from: i32, to: i32, state: &str) {
    for y in from..=to {
        world.put(IVec3::new(x, y, z), state);
    }
}

#[test]
fn unstuck_moves_up_to_the_first_two_block_free_space() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.2, 0.5, 0.0, 0.0);
    put_column(&mut world, 0, 0, 9, 12, "minecraft:stone");
    air(&mut world, IVec3::new(0, 13, 0), IVec3::new(0, 20, 0));

    exec_ok(&mut service, &mut world, "/unstuck");

    assert_eq!(pose(&world).pos.y, 13.0);
    assert_eq!(service.position("alice"), Some(IVec3::new(0, 13, 0)));
}

#[test]
fn unstuck_is_bounded_and_reports_when_no_space_is_free() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    put_column(&mut world, 0, 0, 9, 11, "minecraft:stone");

    let error = exec(&mut service, &mut world, "/unstuck").expect_err("no free space exists");
    assert!(
        matches!(error, WorldEditError::NotFound(_)),
        "unstuck should report a bounded search failure: {error:?}"
    );
    assert_eq!(pose(&world).pos.y, 10.0, "a failed unstuck must not move");
}

#[test]
fn ceil_moves_below_the_ceiling_and_places_glass_support() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 10, 0), IVec3::new(0, 19, 0));
    world.put(IVec3::new(0, 20, 0), "minecraft:stone");

    exec_ok(&mut service, &mut world, "/ceil");

    assert_eq!(pose(&world).pos.y, 18.0);
    assert_eq!(
        world.block_state(IVec3::new(0, 17, 0)).as_deref(),
        Some("minecraft:glass"),
        "ceil should leave a glass block under the player"
    );
}

#[test]
fn ceil_honours_clearance_and_force_flight() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 10, 0), IVec3::new(0, 19, 0));
    world.put(IVec3::new(0, 20, 0), "minecraft:stone");

    exec_ok(&mut service, &mut world, "/ceil -f");
    assert_eq!(pose(&world).pos.y, 18.0);
    assert_eq!(
        world.block_state(IVec3::new(0, 17, 0)).as_deref(),
        Some("minecraft:air"),
        "-f must not leave a glass support block"
    );

    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    exec_ok(&mut service, &mut world, "/ceil 2");
    assert_eq!(pose(&world).pos.y, 16.0);
}

#[test]
fn ascend_passes_through_one_or_more_floors() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 10, 0), IVec3::new(0, 13, 0));
    put_column(&mut world, 0, 0, 14, 14, "minecraft:stone");
    air(&mut world, IVec3::new(0, 15, 0), IVec3::new(0, 19, 0));
    put_column(&mut world, 0, 0, 20, 20, "minecraft:stone");
    air(&mut world, IVec3::new(0, 21, 0), IVec3::new(0, 25, 0));

    exec_ok(&mut service, &mut world, "/ascend");
    assert_eq!(pose(&world).pos.y, 15.0);

    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    exec_ok(&mut service, &mut world, "/ascend 2");
    assert_eq!(pose(&world).pos.y, 21.0);
}

#[test]
fn ascend_reports_a_missing_ceiling() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 10, 0), IVec3::new(0, 30, 0));

    let error = exec(&mut service, &mut world, "/ascend").expect_err("no ceiling");
    assert!(matches!(error, WorldEditError::NotFound(_)), "{error:?}");
}

#[test]
fn descend_passes_through_the_floor_below() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 20.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 20, 0), IVec3::new(0, 21, 0));
    put_column(&mut world, 0, 0, 18, 19, "minecraft:stone");
    air(&mut world, IVec3::new(0, 15, 0), IVec3::new(0, 17, 0));

    exec_ok(&mut service, &mut world, "/descend");

    assert_eq!(pose(&world).pos.y, 16.0);
}

#[test]
fn thru_passes_through_the_wall_the_player_faces() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    // Yaw 0 faces south (+z), so the wall is at z = 1.
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 10, 0), IVec3::new(0, 11, 0));
    put_column(&mut world, 0, 1, 10, 11, "minecraft:stone");
    air(&mut world, IVec3::new(0, 10, 2), IVec3::new(0, 11, 2));

    exec_ok(&mut service, &mut world, "/thru");

    let destination = pose(&world).pos;
    assert_eq!(destination.z.floor() as i32, 2);
    assert_eq!(destination.y, 10.0);
}

#[test]
fn thru_reports_when_there_is_no_wall() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 90.0, 0.0);
    air(&mut world, IVec3::new(-3, 10, 0), IVec3::new(0, 11, 0));

    let error = exec(&mut service, &mut world, "/thru").expect_err("no wall");
    assert!(matches!(error, WorldEditError::NotFound(_)), "{error:?}");
}

#[test]
fn jumpto_teleports_to_the_block_in_the_look_ray() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    // The eye is at y = 11.62, so a block at y = 11 is on the ray.
    world.put(IVec3::new(0, 11, 5), "minecraft:stone");
    air(&mut world, IVec3::new(0, 12, 5), IVec3::new(0, 13, 5));

    exec_ok(&mut service, &mut world, "/jumpto");

    let destination = pose(&world).pos;
    assert_eq!(destination.x.floor() as i32, 0);
    assert_eq!(destination.y, 12.0);
    assert_eq!(destination.z.floor() as i32, 5);
}

#[test]
fn jumpto_reports_when_nothing_is_in_sight() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);

    let error = exec(&mut service, &mut world, "/jumpto").expect_err("no target");
    assert!(matches!(error, WorldEditError::NotFound(_)), "{error:?}");
}

#[test]
fn up_teleports_by_distance_and_places_support() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 10.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 10, 0), IVec3::new(0, 20, 0));

    exec_ok(&mut service, &mut world, "/up 5");

    assert_eq!(pose(&world).pos.y, 15.0);
    assert_eq!(
        world.block_state(IVec3::new(0, 14, 0)).as_deref(),
        Some("minecraft:glass")
    );
}

#[test]
fn up_clamps_to_the_build_height_and_reports_a_dead_end() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    set_pose(&mut world, 0.5, 310.0, 0.5, 0.0, 0.0);
    air(&mut world, IVec3::new(0, 310, 0), IVec3::new(0, 318, 0));

    exec_ok(&mut service, &mut world, "/up 100");
    assert_eq!(pose(&world).pos.y, 318.0, "up clamps to the build height");

    let error = exec(&mut service, &mut world, "/up 1").expect_err("already at the top");
    assert!(matches!(error, WorldEditError::OutOfBounds(_)), "{error:?}");
}

#[test]
fn navigation_requires_a_player_pose() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    for command in [
        "/unstuck", "/ascend", "/descend", "/ceil", "/thru", "/jumpto", "/up 1",
    ] {
        let error = exec(&mut service, &mut world, command)
            .err()
            .unwrap_or_else(|| panic!("{command} should fail without a pose"));
        assert!(
            matches!(error, WorldEditError::CapabilityUnavailable(_)),
            "{command} should report a capability error, got {error:?}"
        );
    }
}

#[test]
fn commands_are_registered_with_aliases_permissions_and_usages() {
    let cases = [
        (
            "/unstuck",
            "//unstuck",
            "sunrise.worldedit.navigation.unstuck",
        ),
        ("/!", "//unstuck", "sunrise.worldedit.navigation.unstuck"),
        ("/ascend", "//ascend", "sunrise.worldedit.navigation.ascend"),
        ("/asc", "//ascend", "sunrise.worldedit.navigation.ascend"),
        (
            "/descend",
            "//descend",
            "sunrise.worldedit.navigation.descend",
        ),
        ("/desc", "//descend", "sunrise.worldedit.navigation.descend"),
        ("/ceil", "//ceil", "sunrise.worldedit.navigation.ceiling"),
        ("/thru", "//thru", "sunrise.worldedit.navigation.thru"),
        ("/jumpto", "//jumpto", "sunrise.worldedit.navigation.jumpto"),
        ("/j", "//jumpto", "sunrise.worldedit.navigation.jumpto"),
        ("/up", "//up", "sunrise.worldedit.navigation.up"),
    ];
    for (raw, name, permission) in cases {
        let command = registry::resolve(raw).unwrap_or_else(|| panic!("{raw} is not registered"));
        assert_eq!(command.name(), name, "{raw}");
        assert_eq!(command.permission(), permission, "{raw}");
        assert!(!command.usages().is_empty(), "{raw} has no usage");
    }
}

#[test]
fn navigation_completion_offers_flags_and_numbers() {
    let (service, _dir) = service();

    let levels = complete(&service, "alice", "/ascend ", &AllowAll);
    assert!(levels.iter().any(|value| value == "1"), "{levels:?}");
    assert!(levels.iter().any(|value| value == "5"), "{levels:?}");

    let ceiling = complete(&service, "alice", "/ceil ", &AllowAll);
    assert!(ceiling.iter().any(|value| value == "-f"), "{ceiling:?}");
    assert!(ceiling.iter().any(|value| value == "2"), "{ceiling:?}");

    let up = complete(&service, "alice", "/up -", &AllowAll);
    assert!(up.iter().any(|value| value == "-g"), "{up:?}");

    let distances = complete(&service, "alice", "/up ", &AllowAll);
    assert!(distances.iter().any(|value| value == "10"), "{distances:?}");
}
