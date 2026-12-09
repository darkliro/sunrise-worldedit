//! Behavioral parity tests for schematic (copy, cut, list, load, save) and utility
//! (drain, fill, fillr, green, snow, thaw, butcher, help, remove) commands.

mod common;

use std::fs;
use std::thread;
use std::time::Duration;

use glam::{IVec3, Vec3};
use sunrise_worldedit::*;

fn service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    (WorldEditService::new(dir.path()), dir)
}

fn exec(
    service: &mut WorldEditService,
    world: &mut dyn WorldEditWorld,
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
    world: &mut dyn WorldEditWorld,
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

struct MockEntityWorld {
    inner: MemoryWorld,
    butcher_calls: Vec<(Vec3, Option<f32>, ButcherFlags)>,
    remove_calls: Vec<(Vec3, Option<f32>, String)>,
}

impl MockEntityWorld {
    fn new() -> Self {
        Self {
            inner: MemoryWorld::new(common::WORLD),
            butcher_calls: Vec::new(),
            remove_calls: Vec::new(),
        }
    }
}

impl MaskContext for MockEntityWorld {}

impl WorldEditWorld for MockEntityWorld {
    fn world_id(&self) -> &str {
        self.inner.world_id()
    }
    fn data_version(&self) -> i32 {
        self.inner.data_version()
    }
    fn ensure_chunks(&mut self, chunks: &[(i32, i32)]) -> ChunkReadiness {
        self.inner.ensure_chunks(chunks)
    }
    fn block_state(&self, pos: IVec3) -> Option<String> {
        self.inner.block_state(pos)
    }
    fn block_nbt(&self, pos: IVec3) -> Option<Nbt> {
        self.inner.block_nbt(pos)
    }
    fn set_block(&mut self, pos: IVec3, state: &str, nbt: Option<&Nbt>) -> Result<()> {
        self.inner.set_block(pos, state, nbt)
    }
    fn butcher_entities(
        &mut self,
        origin: Vec3,
        radius: Option<f32>,
        flags: &ButcherFlags,
    ) -> Result<usize> {
        self.butcher_calls.push((origin, radius, *flags));
        Ok(7)
    }
    fn remove_entities(
        &mut self,
        origin: Vec3,
        radius: Option<f32>,
        entity_type: &str,
    ) -> Result<usize> {
        self.remove_calls
            .push((origin, radius, entity_type.to_owned()));
        Ok(4)
    }
}

#[test]
fn copy_with_mask_copies_only_matching_blocks() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::ZERO, IVec3::new(4, 2, 2));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    service.set_player_pose("alice", IVec3::ZERO);
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 1,0,0");

    exec_ok(&mut service, &mut world, "//copy -m minecraft:stone");

    service.set_player_pose("alice", IVec3::new(0, 0, 2));
    exec_ok(&mut service, &mut world, "//paste");
    assert_eq!(state(&world, IVec3::new(0, 0, 2)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 0, 2)), "minecraft:air");
}

#[test]
fn cut_supports_leave_pattern_and_mask() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::ZERO, IVec3::new(4, 2, 2));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    service.set_player_pose("alice", IVec3::ZERO);
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 1,0,0");

    exec_ok(
        &mut service,
        &mut world,
        "//cut minecraft:glass -m minecraft:stone",
    );
    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:glass");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:dirt");

    service.set_player_pose("alice", IVec3::new(0, 0, 2));
    exec_ok(&mut service, &mut world, "//paste");
    assert_eq!(state(&world, IVec3::new(0, 0, 2)), "minecraft:stone");
    assert_eq!(state(&world, IVec3::new(1, 0, 2)), "minecraft:air");
}

#[test]
fn schematic_save_overwrite_protection_and_formats() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::ZERO, IVec3::new(2, 2, 2));
    world.put(IVec3::ZERO, "minecraft:stone");
    service.set_player_pose("alice", IVec3::ZERO);
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 0,0,0");
    exec_ok(&mut service, &mut world, "//copy");

    exec_ok(&mut service, &mut world, "//schem save house");
    assert!(
        exec(&mut service, &mut world, "//schem save house").is_err(),
        "saving over existing schematic without -f must fail"
    );
    exec_ok(&mut service, &mut world, "//schem save -f house");

    exec_ok(&mut service, &mut world, "//schem save house_v2 v2");
    exec_ok(&mut service, &mut world, "//schem load house_v2 v2");
    assert!(
        exec(&mut service, &mut world, "//schem save house_legacy legacy").is_err(),
        "legacy write is unsupported"
    );
    assert!(exec(&mut service, &mut world, "//schem save bad unknown_fmt").is_err());
}

#[test]
fn schematic_list_supports_aliases_pagination_and_date_sort() {
    let (mut service, dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::ZERO, IVec3::new(1, 1, 1));
    world.put(IVec3::ZERO, "minecraft:stone");
    service.set_player_pose("alice", IVec3::ZERO);
    exec_ok(&mut service, &mut world, "//pos1 0,0,0");
    exec_ok(&mut service, &mut world, "//pos2 0,0,0");
    exec_ok(&mut service, &mut world, "//copy");

    for idx in 0..12 {
        let name = format!("s{:02}", idx);
        exec_ok(&mut service, &mut world, &format!("//schem save {name}"));
    }
    let page1 = exec_ok(&mut service, &mut world, "/schem ls -p 1");
    let page2 = exec_ok(&mut service, &mut world, "/schematic all -p 2");
    assert!(page1.messages.iter().any(|m| m.contains("page 1/2")));
    assert!(page2.messages.iter().any(|m| m.contains("page 2/2")));
    assert!(page2.messages.iter().any(|m| m.contains("s10")));
    assert!(page2.messages.iter().any(|m| m.contains("s11")));

    // Touch s00 last so it is newest under -n and last under -d.
    thread::sleep(Duration::from_millis(20));
    let s00 = dir.path().join("s00.schem");
    let bytes = fs::read(&s00).expect("read s00");
    fs::write(&s00, bytes).expect("rewrite s00");

    let newest = exec_ok(&mut service, &mut world, "//schem list -n");
    let msg = newest.messages.join(" ");
    let list_body = msg.split_once(": ").map_or(msg.as_str(), |(_, rest)| rest);
    assert!(
        list_body.trim_start().starts_with("s00"),
        "expected s00 first in -n list, got {msg:?}"
    );

    let oldest = exec_ok(&mut service, &mut world, "//schem list -d -p 2");
    assert!(
        oldest.messages.iter().any(|m| m.contains("s00")),
        "s00 should be on page 2 when sorted oldest-first: {:?}",
        oldest.messages
    );
}

#[test]
fn drain_traces_connected_pool_only() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-4, -1, -4), IVec3::new(4, 1, 4));
    // Connected pool at x=0,1 with waterlogged stairs at x=2.
    world.put(IVec3::new(0, 0, 0), "minecraft:water[level=0]");
    world.put(IVec3::new(1, 0, 0), "minecraft:water[level=0]");
    world.put(
        IVec3::new(2, 0, 0),
        "minecraft:oak_stairs[waterlogged=true]",
    );
    // Disconnected pool at x=4 (separated by air/stone at x=3).
    world.put(IVec3::new(3, 0, 0), "minecraft:stone");
    world.put(IVec3::new(4, 0, 0), "minecraft:water[level=0]");
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "//drain -w 4");
    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:air");
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:air");
    assert_eq!(
        state(&world, IVec3::new(2, 0, 0)),
        "minecraft:oak_stairs[waterlogged=false]"
    );
    assert_eq!(
        state(&world, IVec3::new(4, 0, 0)),
        "minecraft:water[level=0]",
        "disconnected pool must remain untouched"
    );
}

#[test]
fn fill_respects_walls_and_fillr_reaches_under_overhangs() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-3, -3, -3), IVec3::new(3, 1, 3));
    // Build a stone wall at x = 1 separating x = 0 from x = 2 at y = 0,
    // leaving a tunnel at y = -1 so (2, 0, 0) is only reachable by going down then up.
    for z in -3..=3 {
        world.put(IVec3::new(1, 0, z), "minecraft:stone");
    }
    service.set_player_pose("alice", IVec3::ZERO);

    // //fill cannot climb upward (+Y), so (2, 0, 0) behind the wall stays air.
    exec_ok(&mut service, &mut world, "//fill minecraft:cobblestone 2 2");
    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:cobblestone");
    assert_eq!(state(&world, IVec3::new(0, -1, 0)), "minecraft:cobblestone");
    assert_eq!(state(&world, IVec3::new(2, -1, 0)), "minecraft:cobblestone");
    assert_eq!(
        state(&world, IVec3::new(2, 0, 0)),
        "minecraft:air",
        "//fill must not climb up into overhang pockets"
    );

    // Reset and run //fillr: it climbs up through the tunnel and fills (2, 0, 0).
    let mut world2 = MemoryWorld::new(common::WORLD);
    seed(&mut world2, IVec3::new(-3, -3, -3), IVec3::new(3, 1, 3));
    for z in -3..=3 {
        world2.put(IVec3::new(1, 0, z), "minecraft:stone");
    }
    exec_ok(
        &mut service,
        &mut world2,
        "//fillr minecraft:cobblestone 2 2",
    );
    assert_eq!(
        state(&world2, IVec3::new(2, 0, 0)),
        "minecraft:cobblestone",
        "//fillr must reach upward pockets under center.y"
    );
}

#[test]
fn green_uses_cylinder_and_requires_air_above() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-3, -2, -3), IVec3::new(3, 2, 3));
    // Inside cylinder (r=2): (0,0,0) open, (1,0,0) buried under stone, (2,0,2) outside cylinder (2^2+2^2=8 > 4).
    world.put(IVec3::new(0, 0, 0), "minecraft:dirt");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    world.put(IVec3::new(1, 1, 0), "minecraft:stone");
    world.put(IVec3::new(2, 0, 2), "minecraft:dirt");
    world.put(IVec3::new(0, 0, 1), "minecraft:coarse_dirt");
    service.set_player_pose("alice", IVec3::ZERO);

    exec_ok(&mut service, &mut world, "/green 2 2");
    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:grass_block");
    assert_eq!(
        state(&world, IVec3::new(1, 0, 0)),
        "minecraft:dirt",
        "buried dirt must stay dirt"
    );
    assert_eq!(
        state(&world, IVec3::new(2, 0, 2)),
        "minecraft:dirt",
        "corner outside cylinder must stay dirt"
    );
    assert_eq!(state(&world, IVec3::new(0, 0, 1)), "minecraft:coarse_dirt");

    exec_ok(&mut service, &mut world, "/green -f 2 2");
    assert_eq!(state(&world, IVec3::new(0, 0, 1)), "minecraft:grass_block");
}

#[test]
fn snow_and_thaw_use_cylinder_freeze_water_and_stack_layers() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    seed(&mut world, IVec3::new(-3, -2, -3), IVec3::new(3, 3, 3));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:water[level=0]");
    world.put(IVec3::new(2, 0, 2), "minecraft:stone");
    service.set_player_pose("alice", IVec3::new(0, 1, 0));

    exec_ok(&mut service, &mut world, "/snow 2 2");
    assert_eq!(
        state(&world, IVec3::new(0, 1, 0)),
        "minecraft:snow[layers=1]"
    );
    assert_eq!(state(&world, IVec3::new(1, 0, 0)), "minecraft:ice");
    assert_eq!(
        state(&world, IVec3::new(2, 1, 2)),
        "minecraft:air",
        "outside cylinder must not receive snow"
    );

    // Stacking increments snow layers.
    exec_ok(&mut service, &mut world, "/snow -s 2 2");
    assert_eq!(
        state(&world, IVec3::new(0, 1, 0)),
        "minecraft:snow[layers=2]"
    );

    // Thaw removes snow and melts ice back to water.
    exec_ok(&mut service, &mut world, "/thaw 2 2");
    assert_eq!(state(&world, IVec3::new(0, 1, 0)), "minecraft:air");
    assert_eq!(
        state(&world, IVec3::new(1, 0, 0)),
        "minecraft:water[level=0]"
    );
}

#[test]
fn butcher_and_remove_delegate_to_world_trait() {
    let (mut service, _dir) = service();
    let mut mock = MockEntityWorld::new();
    service.set_player_pose("alice", IVec3::new(10, 64, -5));

    let resp = exec_ok(&mut service, &mut mock, "/butcher 25 -a -f -p -w");
    assert!(resp.messages.iter().any(|m| m.contains("Killed 7 mobs")));
    assert_eq!(mock.butcher_calls.len(), 1);
    let (origin, radius, flags) = mock.butcher_calls[0];
    assert_eq!(origin, Vec3::new(10.0, 64.0, -5.0));
    assert_eq!(radius, Some(25.0));
    assert!(flags.animals && flags.friendly && flags.pets && flags.water);

    let rem = exec_ok(&mut service, &mut mock, "/rem items 15");
    assert!(
        rem.messages
            .iter()
            .any(|m| m.contains("Removed 4 entities"))
    );
    assert_eq!(mock.remove_calls.len(), 1);
    assert_eq!(mock.remove_calls[0].1, Some(15.0));
    assert_eq!(mock.remove_calls[0].2, "items");

    // Default MemoryWorld reports CapabilityUnavailable.
    let mut mem = MemoryWorld::new(common::WORLD);
    assert!(matches!(
        exec(&mut service, &mut mem, "/butcher 10"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
    assert!(matches!(
        exec(&mut service, &mut mem, "/remove arrows 10"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
}

#[test]
fn help_supports_pages_command_lookup_and_subcommands() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    let p1 = exec_ok(&mut service, &mut world, "//help -p 1");
    assert!(!p1.messages.is_empty());

    let fill_help = exec_ok(&mut service, &mut world, "//help fill");
    assert!(
        fill_help.messages.iter().any(|m| m.contains("//fill")),
        "{:?}",
        fill_help.messages
    );

    let subs = exec_ok(&mut service, &mut world, "//help -s worldedit");
    assert!(!subs.messages.is_empty());
}
