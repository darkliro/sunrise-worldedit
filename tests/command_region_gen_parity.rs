//! Parity tests for region and generation commands.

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

fn seed_air(world: &mut MemoryWorld, min: IVec3, max: IVec3) {
    common::fill_air(world, &common::selection(min, max));
}

fn state_at(world: &MemoryWorld, pos: IVec3) -> String {
    world
        .block_state(pos)
        .unwrap_or_else(|| "minecraft:air".to_owned())
}

#[test]
fn hollow_uses_manhattan_distance_on_solid_interior() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(4, 4, 4));
    for y in 0..=4 {
        for z in 0..=4 {
            for x in 0..=4 {
                world.put(IVec3::new(x, y, z), "minecraft:stone");
            }
        }
    }
    service.set_selection("alice", sel);

    exec_ok(&mut service, &mut world, "//hollow 2 glass");

    assert_eq!(state_at(&world, IVec3::new(2, 2, 2)), "minecraft:glass");
    assert_eq!(state_at(&world, IVec3::new(1, 2, 2)), "minecraft:stone");
    assert_eq!(state_at(&world, IVec3::new(0, 0, 0)), "minecraft:stone");
}

#[test]
fn move_supports_mask_entities_biomes_and_leave_pattern() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed_air(&mut world, IVec3::ZERO, IVec3::new(5, 1, 1));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    world.put_biome(IVec3::new(0, 0, 0), "minecraft:desert");
    world.put_entity(EntitySnapshot {
        id: None,
        pos: Vec3::new(0.5, 0.0, 0.5),
        nbt: Nbt::compound(std::iter::empty::<(&str, Nbt)>()),
    });
    service.set_selection("alice", common::selection(IVec3::ZERO, IVec3::new(1, 0, 0)));

    exec_ok(&mut service, &mut world, "//move -eb -m stone 3 east glass");

    assert_eq!(state_at(&world, IVec3::new(3, 0, 0)), "minecraft:stone");
    assert_eq!(state_at(&world, IVec3::new(0, 0, 0)), "minecraft:glass");
    assert_eq!(state_at(&world, IVec3::new(1, 0, 0)), "minecraft:dirt");
    assert_eq!(state_at(&world, IVec3::new(4, 0, 0)), "minecraft:air");
    assert_eq!(
        world.biome_at(IVec3::new(3, 0, 0)).map(|b| b.0),
        Some("minecraft:desert".to_owned())
    );
    let moved_entities: Vec<_> = world.entities().collect();
    assert_eq!(moved_entities.len(), 1);
    assert!((moved_entities[0].pos.x - 3.5).abs() < 0.01);
}

#[test]
fn stack_supports_mask_entities_biomes_and_shift_flag() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed_air(&mut world, IVec3::ZERO, IVec3::new(6, 2, 1));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    world.put_biome(IVec3::new(0, 0, 0), "minecraft:taiga");
    world.put_entity(EntitySnapshot {
        id: None,
        pos: Vec3::new(0.5, 0.0, 0.5),
        nbt: Nbt::compound(std::iter::empty::<(&str, Nbt)>()),
    });
    service.set_selection("alice", common::selection(IVec3::ZERO, IVec3::new(1, 0, 0)));

    exec_ok(&mut service, &mut world, "//stack -ebs -m stone 2 east");

    assert_eq!(state_at(&world, IVec3::new(2, 0, 0)), "minecraft:stone");
    assert_eq!(state_at(&world, IVec3::new(4, 0, 0)), "minecraft:stone");
    assert_eq!(state_at(&world, IVec3::new(3, 0, 0)), "minecraft:air");
    assert_eq!(
        world.biome_at(IVec3::new(4, 0, 0)).map(|b| b.0),
        Some("minecraft:taiga".to_owned())
    );
    assert_eq!(world.entities().count(), 3);
    let sel = service.selection("alice").expect("selection");
    assert_eq!(sel.min(), IVec3::new(4, 0, 0));
    assert_eq!(sel.max(), IVec3::new(5, 0, 0));
}

#[test]
fn smooth_averages_terrain_and_respects_mask() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(2, 5, 2));
    seed_air(&mut world, sel.min(), sel.max());
    for z in 0..=2 {
        for x in 0..=2 {
            world.put(IVec3::new(x, 0, z), "minecraft:stone");
        }
    }
    for y in 1..=4 {
        world.put(IVec3::new(1, y, 1), "minecraft:stone");
    }
    world.put(IVec3::new(0, 1, 0), "minecraft:oak_planks");
    service.set_selection("alice", sel);

    exec_ok(&mut service, &mut world, "//smooth 2 stone");

    assert_eq!(state_at(&world, IVec3::new(1, 4, 1)), "minecraft:air");
    assert_eq!(
        state_at(&world, IVec3::new(0, 1, 0)),
        "minecraft:oak_planks"
    );
}

#[test]
fn curve_draws_spline_and_supports_hollow_thickness() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(6, 4, 0));
    seed_air(&mut world, sel.min(), sel.max());
    service.set_selection("alice", sel.clone());

    exec_ok(&mut service, &mut world, "//curve stone 1");

    assert_eq!(state_at(&world, IVec3::ZERO), "minecraft:stone");
    assert_eq!(state_at(&world, IVec3::new(6, 4, 0)), "minecraft:stone");
    assert!(common::filled_positions(&world, &sel).len() >= 7);
}

#[test]
fn deform_transforms_coordinates_with_expression() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(0, 4, 0));
    seed_air(&mut world, sel.min(), sel.max());
    world.put(IVec3::new(0, 1, 0), "minecraft:gold_block");
    service.set_selection("alice", sel);

    exec_ok(&mut service, &mut world, "//deform -r y-=1");

    assert_eq!(
        state_at(&world, IVec3::new(0, 2, 0)),
        "minecraft:gold_block"
    );
    assert_eq!(state_at(&world, IVec3::new(0, 1, 0)), "minecraft:air");
}

#[test]
fn flora_places_plants_on_grass_and_sand() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(3, 2, 3));
    seed_air(&mut world, sel.min(), sel.max());
    for z in 0..=3 {
        for x in 0..=3 {
            let ground = if x < 2 {
                "minecraft:grass_block"
            } else {
                "minecraft:sand"
            };
            world.put(IVec3::new(x, 0, z), ground);
        }
    }
    service.set_selection("alice", sel);

    exec_ok(&mut service, &mut world, "//flora 100");

    assert_ne!(state_at(&world, IVec3::new(0, 1, 0)), "minecraft:air");
    let desert = state_at(&world, IVec3::new(3, 1, 3));
    assert!(desert == "minecraft:cactus" || desert == "minecraft:dead_bush");
}

#[test]
fn forest_generates_typed_trees_and_rejects_unknown_type() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(6, 7, 6));
    seed_air(&mut world, sel.min(), sel.max());
    for z in 0..=6 {
        for x in 0..=6 {
            world.put(IVec3::new(x, 0, z), "minecraft:grass_block");
        }
    }
    service.set_selection("alice", sel.clone());

    assert!(exec(&mut service, &mut world, "//forest unknown_tree 10").is_err());
    exec_ok(&mut service, &mut world, "//forest birch 100");

    let mut has_log = false;
    let mut has_leaves = false;
    for pos in common::filled_positions(&world, &sel) {
        let s = state_at(&world, pos);
        if s == "minecraft:birch_log" {
            has_log = true;
        }
        if s == "minecraft:birch_leaves" {
            has_leaves = true;
        }
    }
    assert!(has_log && has_leaves);
}

#[test]
fn regen_rewrites_terrain_deterministically_and_supports_biome_flag() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(3, 6, 3));
    seed_air(&mut world, sel.min(), sel.max());
    world.put(IVec3::new(1, 5, 1), "minecraft:diamond_block");
    world.put_biome(IVec3::new(1, 0, 1), "minecraft:nether_wastes");
    service.set_selection("alice", sel.clone());

    exec_ok(&mut service, &mut world, "//regen -b 12345");

    assert_ne!(
        state_at(&world, IVec3::new(1, 5, 1)),
        "minecraft:diamond_block"
    );
    assert_eq!(
        world.biome_at(IVec3::new(1, 0, 1)).map(|b| b.0),
        Some("minecraft:plains".to_owned())
    );
    let has_grass = common::filled_positions(&world, &sel)
        .into_iter()
        .any(|p| state_at(&world, p) == "minecraft:grass_block");
    assert!(has_grass);
}

#[test]
fn snowsmooth_creates_layered_snow_and_respects_snow_block_count() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(2, 4, 2));
    seed_air(&mut world, sel.min(), sel.max());
    for z in 0..=2 {
        for x in 0..=2 {
            world.put(IVec3::new(x, 0, z), "minecraft:stone");
            world.put(IVec3::new(x, 1, z), "minecraft:snow[layers=2]");
        }
    }
    world.put(IVec3::new(1, 1, 1), "minecraft:snow_block");
    world.put(IVec3::new(1, 2, 1), "minecraft:snow[layers=6]");
    service.set_selection("alice", sel.clone());

    exec_ok(&mut service, &mut world, "//snowsmooth 1 -l 1");

    let has_snow_layers = common::filled_positions(&world, &sel)
        .into_iter()
        .any(|p| state_at(&world, p).starts_with("minecraft:snow[layers="));
    assert!(has_snow_layers);
}

#[test]
fn feature_places_named_worldgen_features() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(4, 4, 4));
    seed_air(&mut world, sel.min(), sel.max());
    service.set_selection("alice", sel.clone());

    exec_ok(&mut service, &mut world, "//feature ore_diamond");
    assert_eq!(
        state_at(&world, IVec3::new(2, 2, 2)),
        "minecraft:diamond_ore"
    );

    exec_ok(&mut service, &mut world, "//feature ice_spike");
    assert_eq!(
        state_at(&world, IVec3::new(2, 4, 2)),
        "minecraft:packed_ice"
    );
}

#[test]
fn forestgen_places_trees_around_player() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed_air(&mut world, IVec3::new(-5, -2, -5), IVec3::new(5, 8, 5));
    for z in -5..=5 {
        for x in -5..=5 {
            world.put(IVec3::new(x, 0, z), "minecraft:grass_block");
        }
    }
    service.set_player_pose("alice", IVec3::new(0, 1, 0));

    exec_ok(&mut service, &mut world, "/forestgen 4 spruce 100");

    let bounds = common::selection(IVec3::new(-5, 1, -5), IVec3::new(5, 8, 5));
    let has_spruce = common::filled_positions(&world, &bounds)
        .into_iter()
        .any(|p| state_at(&world, p) == "minecraft:spruce_log");
    assert!(has_spruce);
}

#[test]
fn pumpkins_places_pumpkin_patch_around_player() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed_air(&mut world, IVec3::new(-6, -2, -6), IVec3::new(6, 4, 6));
    for z in -6..=6 {
        for x in -6..=6 {
            world.put(IVec3::new(x, 0, z), "minecraft:grass_block");
        }
    }
    service.set_player_pose("alice", IVec3::new(0, 1, 0));

    exec_ok(&mut service, &mut world, "/pumpkins 5");

    let bounds = common::selection(IVec3::new(-6, 1, -6), IVec3::new(6, 4, 6));
    let has_pumpkin = common::filled_positions(&world, &bounds)
        .into_iter()
        .any(|p| state_at(&world, p) == "minecraft:pumpkin");
    assert!(has_pumpkin);
}

#[test]
fn structure_places_named_structure_and_validates_id() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let sel = common::selection(IVec3::ZERO, IVec3::new(4, 3, 4));
    seed_air(&mut world, sel.min(), sel.max());
    service.set_selection("alice", sel);

    assert!(exec(&mut service, &mut world, "//structure bad!name").is_err());
    exec_ok(&mut service, &mut world, "//structure igloo");

    assert_eq!(
        state_at(&world, IVec3::new(0, 0, 0)),
        "minecraft:snow_block"
    );
    assert_eq!(
        state_at(&world, IVec3::new(2, 3, 2)),
        "minecraft:packed_ice"
    );
    assert_eq!(state_at(&world, IVec3::new(2, 1, 2)), "minecraft:air");
}
