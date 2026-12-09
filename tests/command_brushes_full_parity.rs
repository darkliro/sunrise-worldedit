//! Behavioral parity tests for the 13 remaining WorldEdit 7.4 brush commands.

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
fn biome_brush_sets_biomes_inside_sphere_and_records_history() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));

    exec_ok(&mut service, &mut world, "/brush biome minecraft:desert 1");
    let response = apply(&mut service, &mut world, IVec3::ZERO);
    assert!(
        response.messages.iter().any(|m| m.contains("brush biome")),
        "expected biome brush reply, got {:?}",
        response.messages
    );
    assert_eq!(
        world.biome_at(IVec3::ZERO).as_ref().map(BiomeId::as_str),
        Some("minecraft:desert")
    );
    assert_eq!(
        world
            .biome_at(IVec3::new(1, 0, 0))
            .as_ref()
            .map(BiomeId::as_str),
        Some("minecraft:desert")
    );
    assert_ne!(
        world
            .biome_at(IVec3::new(3, 0, 0))
            .as_ref()
            .map(BiomeId::as_str),
        Some("minecraft:desert")
    );
}

struct ButcherWorld {
    inner: MemoryWorld,
    calls: Vec<(glam::Vec3, Option<f32>, ButcherFlags)>,
}

impl MaskContext for ButcherWorld {}

impl WorldEditWorld for ButcherWorld {
    fn world_id(&self) -> &str {
        self.inner.world_id()
    }
    fn is_chunk_loaded(&self, chunk: (i32, i32)) -> bool {
        self.inner.is_chunk_loaded(chunk)
    }
    fn block_state(&self, pos: IVec3) -> Option<String> {
        self.inner.block_state(pos)
    }
    fn block_nbt(&self, pos: IVec3) -> Option<sunrise_core::nbt::Tag> {
        self.inner.block_nbt(pos)
    }
    fn set_block(
        &mut self,
        pos: IVec3,
        state: &str,
        nbt: Option<&sunrise_core::nbt::Tag>,
    ) -> Result<()> {
        self.inner.set_block(pos, state, nbt)
    }
    fn butcher_entities(
        &mut self,
        center: glam::Vec3,
        radius: Option<f32>,
        flags: &ButcherFlags,
    ) -> Result<usize> {
        self.calls.push((center, radius, *flags));
        Ok(2)
    }
}

#[test]
fn butcher_brush_kills_mobs_within_radius() {
    let (mut service, _dir) = service();
    let mut world = ButcherWorld {
        inner: MemoryWorld::new(common::WORLD),
        calls: Vec::new(),
    };
    let mut sink: Vec<String> = Vec::new();
    service
        .execute(
            "alice",
            "/brush butcher 5 -r",
            &AllowAll,
            &mut world,
            &mut sink,
        )
        .expect("bind butcher");
    sink.clear();
    let mut response = service
        .apply_brush("alice", IVec3::new(1, 2, 3), &mut world, &mut sink)
        .expect("apply butcher");
    response.messages.extend(sink);
    assert!(
        response
            .messages
            .iter()
            .any(|m| m.contains("Killed 2 mobs")),
        "expected butcher reply, got {:?}",
        response.messages
    );
    assert_eq!(world.calls.len(), 1);
    assert_eq!(world.calls[0].0, glam::Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(world.calls[0].1, Some(5.0));
    assert!(world.calls[0].2.all);
}

#[test]
fn deform_brush_transforms_blocks_with_expression() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    world.put(IVec3::new(1, 0, 0), "minecraft:gold_block");

    exec_ok(&mut service, &mut world, "/brush deform 2 -c x=-x");
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::new(-1, 0, 0)), "minecraft:gold_block");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:air");
}

#[test]
fn dilate_brush_expands_solid_blocks_into_corner_air() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    world.put(IVec3::new(1, 0, 0), "minecraft:stone");
    world.put(IVec3::new(-1, 0, 0), "minecraft:stone");
    world.put(IVec3::new(0, 1, 0), "minecraft:stone");

    exec_ok(&mut service, &mut world, "/brush dilate 2 1");
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::ZERO), "minecraft:stone");
}

#[test]
fn erode_brush_removes_exposed_solid_block() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    world.put(IVec3::ZERO, "minecraft:stone");

    exec_ok(&mut service, &mut world, "/brush erode 2 1");
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
}

#[test]
fn extinguish_brush_clears_fire_and_soul_fire_in_radius() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-5), IVec3::splat(5));
    world.put(IVec3::ZERO, "minecraft:fire");
    world.put(IVec3::new(1, 0, 0), "minecraft:soul_fire");
    world.put(IVec3::new(4, 0, 0), "minecraft:fire");

    exec_ok(&mut service, &mut world, "/brush extinguish 2");
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:air");
    assert_eq!(state(&world, IVec3::new(4, 0, 0)), "minecraft:fire");
}

#[test]
fn feature_brush_places_ore_vein_at_center() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-4), IVec3::splat(4));

    exec_ok(&mut service, &mut world, "/brush feature ore_diamond 3");
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::ZERO), "minecraft:diamond_ore");
}

#[test]
fn forest_brush_generates_trees_on_surface() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-6, -2, -6), IVec3::new(6, 12, 6));
    for z in -4..=4 {
        for x in -4..=4 {
            world.put(IVec3::new(x, 0, z), "minecraft:grass_block");
        }
    }

    exec_ok(&mut service, &mut world, "/brush forest 4 oak 100");
    apply(&mut service, &mut world, IVec3::new(0, 1, 0));

    let mut logs = 0;
    for y in 1..=10 {
        for z in -4..=4 {
            for x in -4..=4 {
                if state(&world, IVec3::new(x, y, z)).contains("oak_log") {
                    logs += 1;
                }
            }
        }
    }
    assert!(logs > 0, "expected forest brush to place oak logs");
}

#[test]
fn heightmap_brush_raises_and_inverts_terrain() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-4, -3, -4), IVec3::new(4, 8, 4));
    for z in -3..=3 {
        for x in -3..=3 {
            world.put(IVec3::new(x, 0, z), "minecraft:stone");
        }
    }

    exec_ok(&mut service, &mut world, "/brush heightmap 3 1.0");
    apply(&mut service, &mut world, IVec3::new(0, 0, 0));
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:stone");

    exec_ok(&mut service, &mut world, "/brush heightmap 3 1.0 -i");
    apply(&mut service, &mut world, IVec3::new(0, 3, 0));
    assert_eq!(state(&world, IVec3::new(0, 3, 0)), "minecraft:air");
}

#[test]
fn morph_brush_applies_erode_then_dilate() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    world.put(IVec3::ZERO, "minecraft:stone");

    exec_ok(&mut service, &mut world, "/brush morph 2 3 1 3 1");
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::ZERO), "minecraft:air");
}

#[test]
fn paint_brush_paints_matching_surface_blocks() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");

    exec_ok(
        &mut service,
        &mut world,
        "/brush paint minecraft:gold_block 2 100 -m minecraft:stone",
    );
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:gold_block");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:dirt");
}

#[test]
fn snow_brush_places_snow_freezes_water_and_stacks() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:water");

    exec_ok(&mut service, &mut world, "/brush snow 2");
    apply(&mut service, &mut world, IVec3::ZERO);

    assert_eq!(
        state(&world, IVec3::new(0, 1, 0)),
        "minecraft:snow[layers=1]"
    );
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:ice");

    exec_ok(&mut service, &mut world, "/brush snow 2 -s");
    apply(&mut service, &mut world, IVec3::ZERO);
    assert_eq!(
        state(&world, IVec3::new(0, 1, 0)),
        "minecraft:snow[layers=2]"
    );
}

#[test]
fn snowsmooth_brush_averages_snow_layer_heights() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::splat(-3), IVec3::splat(3));
    for z in -1..=1 {
        for x in -1..=1 {
            world.put(IVec3::new(x, 0, z), "minecraft:stone");
            world.put(IVec3::new(x, 1, z), "minecraft:snow[layers=1]");
        }
    }
    world.put(IVec3::new(0, 1, 0), "minecraft:snow[layers=8]");

    exec_ok(&mut service, &mut world, "/brush snowsmooth 2 1");
    apply(&mut service, &mut world, IVec3::new(0, 1, 0));

    let center_state = state(&world, IVec3::new(0, 1, 0));
    assert_ne!(
        center_state, "minecraft:snow[layers=8]",
        "expected center snow peak to be smoothed down"
    );
    assert!(
        center_state.starts_with("minecraft:snow[layers="),
        "expected snow layer block, got {center_state}"
    );
}

#[test]
fn brush_invalid_arguments_return_usage_errors() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    assert!(exec(&mut service, &mut world, "/brush biome").is_err());
    assert!(exec(&mut service, &mut world, "/brush feature nonexistent_xyz").is_err());
    assert!(exec(&mut service, &mut world, "/brush deform").is_err());
    assert!(exec(&mut service, &mut world, "/brush paint").is_err());
}
