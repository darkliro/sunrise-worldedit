//! Utility command family: holes, fluids, near-player edits and `//calculate`.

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
fn fill_and_fillr_place_blocks_in_air_only() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::splat(2));
    world.put(IVec3::new(0, 0, 0), "minecraft:dirt");
    service.set_player_pose("alice", IVec3::ZERO);

    let response = exec_ok(&mut service, &mut world, "//fill minecraft:stone 1");
    assert_eq!(
        response.blocks_changed, 8,
        "the dirt cell is not overwritten"
    );
    assert_eq!(state(&world, IVec3::new(1, 0, 1)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:dirt");

    exec_ok(&mut service, &mut world, "//fillr minecraft:stone 1 2");
    assert_eq!(state(&world, IVec3::new(-1, -1, -1)), "minecraft:stone");
}

#[test]
fn fixwater_and_fixlava_set_level_zero() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::splat(2));
    world.put(IVec3::new(0, 0, 0), "minecraft:water[level=3]");
    world.put(IVec3::new(1, 0, 0), "minecraft:lava[level=2]");
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//fixwater 1");
    assert_eq!(
        state(&world, IVec3::new(0, 0, 0)),
        "minecraft:water[level=0]"
    );

    exec_ok(&mut service, &mut world, "//fixlava 1");
    assert_eq!(
        state(&world, IVec3::new(1, 0, 0)),
        "minecraft:lava[level=0]"
    );
}

#[test]
fn drain_removes_water_and_optionally_unwaterlogs() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::splat(2));
    world.put(IVec3::new(0, 0, 0), "minecraft:water[level=0]");
    world.put(
        IVec3::new(1, 0, 0),
        "minecraft:oak_stairs[waterlogged=true]",
    );
    world.put(IVec3::new(2, 0, 0), "minecraft:stone");
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//drain -w 2");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
    assert_eq!(
        state(&world, IVec3::new(1, 0, 0)),
        "minecraft:oak_stairs[waterlogged=false]"
    );
    assert_eq!(state(&world, IVec3::new(2, 0, 0)), "minecraft:stone");
}

#[test]
fn removeabove_and_removebelow_only_touch_their_side() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-1, -2, -1), IVec3::new(1, 2, 1));
    world.put(IVec3::new(0, 1, 0), "minecraft:stone");
    world.put(IVec3::new(0, -1, 0), "minecraft:dirt");
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//removeabove 1 2");
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:air");

    exec_ok(&mut service, &mut world, "//removebelow 1 2");
    assert_eq!(state(&world, IVec3::new(0, -1, 0)), "minecraft:air");
}

#[test]
fn removenear_and_replacenear_use_masks() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::splat(2));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    world.put(IVec3::new(2, 0, 0), "minecraft:dirt");
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//removenear minecraft:stone 1");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");

    exec_ok(
        &mut service,
        &mut world,
        "//replacenear 1 minecraft:dirt minecraft:stone",
    );
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:stone");
    assert_eq!(
        state(&world, IVec3::new(2, 0, 0)),
        "minecraft:dirt",
        "outside the radius"
    );
}

#[test]
fn green_converts_dirt_and_optionally_coarse_dirt() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-2), IVec3::splat(2));
    world.put(IVec3::new(0, 0, 0), "minecraft:dirt");
    world.put(IVec3::new(1, 0, 0), "minecraft:coarse_dirt");
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//green 1 1");
    assert_eq!(state(&world, IVec3::ZERO), "minecraft:grass_block");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:coarse_dirt");

    exec_ok(&mut service, &mut world, "//green -f 1 1");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:grass_block");
}

#[test]
fn snow_thaw_and_extinguish_update_the_top_layer() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-1, -1, -1), IVec3::new(1, 2, 1));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 1, 0), "minecraft:fire");
    service.set_player_pose("alice", IVec3::new(0, 1, 0));

    exec_ok(&mut service, &mut world, "//snow 1 1");
    assert_eq!(
        state(&world, IVec3::new(0, 1, 0)),
        "minecraft:snow[layers=1]"
    );

    exec_ok(&mut service, &mut world, "//thaw 1 2");
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:air");

    exec_ok(&mut service, &mut world, "//extinguish 1");
    assert_eq!(state(&world, IVec3::new(1, 1, 0)), "minecraft:air");
}

#[test]
fn calculate_evaluates_the_expression() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    let response = exec_ok(&mut service, &mut world, "//calc 3 + 4");
    assert!(
        response
            .messages
            .iter()
            .any(|message| message.contains('7')),
        "{:?}",
        response.messages
    );
    assert!(exec(&mut service, &mut world, "//calculate").is_err());
}
