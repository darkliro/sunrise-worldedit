//! Unified parity tests for all 20 selection + navigation command topics.

mod common;

use glam::{IVec3, Vec3};
use sunrise_worldedit::*;

struct RaycastWorld {
    inner: MemoryWorld,
    raycast_hit: Option<IVec3>,
}

impl RaycastWorld {
    fn new(world_id: &str, raycast_hit: Option<IVec3>) -> Self {
        Self {
            inner: MemoryWorld::new(world_id),
            raycast_hit,
        }
    }
}

impl MaskContext for RaycastWorld {}

impl WorldEditWorld for RaycastWorld {
    fn world_id(&self) -> &str {
        self.inner.world_id()
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        WorldEditWorld::block_state(&self.inner, pos)
    }

    fn block_nbt(&self, pos: IVec3) -> Option<Nbt> {
        self.inner.block_nbt(pos)
    }

    fn set_block(&mut self, pos: IVec3, state: &str, nbt: Option<&Nbt>) -> Result<()> {
        self.inner.set_block(pos, state, nbt)
    }

    fn notify_block(&mut self, pos: IVec3) {
        self.inner.notify_block(pos);
    }

    fn player_pose(&self, player: &str) -> Option<PlayerPose> {
        self.inner.player_pose(player)
    }

    fn teleport_player(&mut self, player: &str, pose: PlayerPose) -> Result<()> {
        self.inner.teleport_player(player, pose)
    }

    fn raycast_target(
        &self,
        _player: &str,
        _max_distance: f32,
        _mask: Option<&BlockMask>,
    ) -> Result<Option<IVec3>> {
        Ok(self.raycast_hit)
    }
}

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
    service.execute("alice", command, &AllowAll, world, &mut sink)
}

fn exec_ok(
    service: &mut WorldEditService,
    world: &mut dyn WorldEditWorld,
    command: &str,
) -> CommandResponse {
    exec(service, world, command).unwrap_or_else(|e| panic!("command {command:?} failed: {e}"))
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

#[test]
fn hpos1_and_hpos2_use_host_raycast_target() {
    let (mut service, _dir) = service();
    let mut world = RaycastWorld::new(common::WORLD, Some(IVec3::new(10, 64, 20)));

    let r1 = exec_ok(&mut service, &mut world, "//hpos1");
    assert!(r1.messages[0].contains("10, 64, 20"));

    world.raycast_hit = Some(IVec3::new(14, 70, 25));
    let r2 = exec_ok(&mut service, &mut world, "//hpos2");
    assert!(r2.messages[0].contains("14, 70, 25"));

    let sel = service.sessions.selection("alice").expect("selection");
    assert_eq!(sel.pos1, IVec3::new(10, 64, 20));
    assert_eq!(sel.pos2, IVec3::new(14, 70, 25));

    world.raycast_hit = None;
    assert!(matches!(
        exec(&mut service, &mut world, "//hpos1"),
        Err(WorldEditError::NotFound(_))
    ));
}

#[test]
fn toggleeditwand_toggles_session_edit_wand_flag() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    assert!(service.sessions.player_mut("alice").edit_wand_enabled);

    let off = exec_ok(&mut service, &mut world, "/toggleeditwand");
    assert!(off.messages[0].contains("disabled"));
    assert!(!service.sessions.player_mut("alice").edit_wand_enabled);

    let on = exec_ok(&mut service, &mut world, "//toggleeditwand");
    assert!(on.messages[0].contains("enabled"));
    assert!(service.sessions.player_mut("alice").edit_wand_enabled);

    assert!(matches!(
        exec(&mut service, &mut world, "/toggleeditwand extra"),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn selection_geometry_pos_chunk_trim_sel_size_distr_expand_contract_wand() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(0, 60, 0), IVec3::new(6, 68, 6)),
    );
    world.put(IVec3::new(1, 62, 1), "minecraft:stone");
    world.put(IVec3::new(2, 62, 1), "minecraft:oak_planks");
    world.put(IVec3::new(2, 63, 2), "minecraft:stone");

    // pos + -s
    exec_ok(&mut service, &mut world, "//pos 0,60,0 4,66,4 -s cuboid");
    let sel = service.sessions.selection("alice").expect("selection");
    assert_eq!(sel.min(), IVec3::new(0, 60, 0));
    assert_eq!(sel.max(), IVec3::new(4, 66, 4));

    // trim
    exec_ok(&mut service, &mut world, "//trim");
    let sel = service.sessions.selection("alice").expect("trimmed");
    assert_eq!(sel.min(), IVec3::new(1, 62, 1));
    assert_eq!(sel.max(), IVec3::new(2, 63, 2));

    // size + distr
    let size_resp = exec_ok(&mut service, &mut world, "//size");
    assert!(size_resp.messages[0].contains("2x2x2"));
    let distr_resp = exec_ok(&mut service, &mut world, "//distr -d -m stone");
    assert!(distr_resp.messages.iter().any(|m| m.contains("stone")));

    // expand, expand vert, contract
    exec_ok(&mut service, &mut world, "//expand 2 up");
    assert_eq!(
        service.sessions.selection("alice").expect("exp").max().y,
        65
    );
    exec_ok(&mut service, &mut world, "//contract 1 up");
    assert_eq!(
        service.sessions.selection("alice").expect("con").max().y,
        64
    );
    exec_ok(&mut service, &mut world, "//expand vert");
    let vert = service.sessions.selection("alice").expect("vert");
    assert_eq!(vert.min().y, -64);
    assert_eq!(vert.max().y, 319);

    // chunk -c and -s
    exec_ok(&mut service, &mut world, "//chunk -c 1 2");
    let chunk_sel = service.sessions.selection("alice").expect("chunk");
    assert_eq!(chunk_sel.min(), IVec3::new(16, -64, 32));
    assert_eq!(chunk_sel.max(), IVec3::new(31, 319, 47));

    // sel, desel aliases, wand
    let sel_resp = exec_ok(&mut service, &mut world, "//sel -d sphere");
    assert!(sel_resp.messages[0].contains("sphere"));
    exec_ok(&mut service, &mut world, "/;");
    assert!(service.sessions.selection("alice").is_none());

    let wand_resp = exec_ok(&mut service, &mut world, "//wand");
    assert!(!wand_resp.messages.is_empty());
}

#[test]
fn navigation_all_seven_commands_and_raycast_jumpto() {
    let (mut service, _dir) = service();

    // 1. jumpto using WorldEditWorld::raycast_target
    let mut rworld = RaycastWorld::new(common::WORLD, Some(IVec3::new(0, 64, 8)));
    common::fill_air(
        &mut rworld.inner,
        &common::selection(IVec3::new(-1, 63, -1), IVec3::new(1, 70, 10)),
    );
    rworld.inner.put(IVec3::new(0, 64, 8), "minecraft:stone");
    set_pose(&mut rworld.inner, 0.5, 64.0, 0.5, 0.0, 0.0);

    exec_ok(&mut service, &mut rworld, "/j");
    assert_eq!(
        rworld.inner.player_pose("alice").expect("pose").pos,
        Vec3::new(0.5, 65.0, 8.5)
    );

    // 2. unstuck, ascend, descend, ceil, thru, up on MemoryWorld
    let mut world = MemoryWorld::new(common::WORLD);
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(-2, 55, -2), IVec3::new(2, 95, 10)),
    );
    // Floor at 60, ceiling at 68, second ceiling at 74
    world.put(IVec3::new(0, 60, 0), "minecraft:stone");
    world.put(IVec3::new(0, 68, 0), "minecraft:stone");
    world.put(IVec3::new(0, 74, 0), "minecraft:stone");

    // unstuck: start inside stone at y=60
    set_pose(&mut world, 0.5, 60.0, 0.5, 0.0, 0.0);
    exec_ok(&mut service, &mut world, "/!");
    assert_eq!(world.player_pose("alice").expect("pose").pos.y, 61.0);

    // ceil with clearance 1 and -f (no glass)
    exec_ok(&mut service, &mut world, "/ceil -f 1");
    assert_eq!(world.player_pose("alice").expect("pose").pos.y, 65.0);
    assert_eq!(
        world.block_state(IVec3::new(0, 64, 0)).as_deref(),
        Some("minecraft:air")
    );

    // ascend 2 levels (past 68 and 74)
    exec_ok(&mut service, &mut world, "/asc 2");
    assert_eq!(world.player_pose("alice").expect("pose").pos.y, 75.0);

    // descend 1 level (below 74 -> y=72)
    exec_ok(&mut service, &mut world, "/desc 1");
    assert_eq!(world.player_pose("alice").expect("pose").pos.y, 72.0);

    // up 5 with glass support
    exec_ok(&mut service, &mut world, "/up 5");
    assert_eq!(world.player_pose("alice").expect("pose").pos.y, 77.0);

    // thru a 2-block wall facing +Z (yaw 0)
    set_pose(&mut world, 0.5, 61.0, 0.5, 0.0, 0.0);
    world.put(IVec3::new(0, 61, 1), "minecraft:stone");
    world.put(IVec3::new(0, 61, 2), "minecraft:stone");
    exec_ok(&mut service, &mut world, "/thru");
    assert_eq!(world.player_pose("alice").expect("pose").pos.z, 3.5);
}
