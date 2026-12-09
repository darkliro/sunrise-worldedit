//! Behavioral parity tests for the `snapshot` and `superpickaxe` command families.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use glam::IVec3;
use sunrise_worldedit::model::snapshot::{SnapshotClock, SnapshotStore, SnapshotTime};
use sunrise_worldedit::*;

const WORLD: &str = "test:world";

struct MutableClock {
    time: Arc<AtomicU64>,
}

impl SnapshotClock for MutableClock {
    fn now(&self) -> SnapshotTime {
        SnapshotTime {
            tick: 0,
            time: self.time.load(Ordering::SeqCst),
        }
    }
}

struct SnapshotWorld {
    inner: MemoryWorld,
    snapshots: SnapshotStore,
}

impl SnapshotWorld {
    fn new(root: std::path::PathBuf, clock_time: Arc<AtomicU64>) -> Self {
        Self {
            inner: MemoryWorld::new(WORLD),
            snapshots: SnapshotStore::with_clock(root, MutableClock { time: clock_time }),
        }
    }
}

impl MaskContext for SnapshotWorld {}

impl WorldEditWorld for SnapshotWorld {
    fn world_id(&self) -> &str {
        self.inner.world_id()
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

    fn is_chunk_loaded(&self, chunk: (i32, i32)) -> bool {
        self.inner.is_chunk_loaded(chunk)
    }

    fn ensure_chunks(&mut self, chunks: &[(i32, i32)]) -> ChunkReadiness {
        self.inner.ensure_chunks(chunks)
    }

    fn snapshot_store(&self) -> Option<&SnapshotStore> {
        Some(&self.snapshots)
    }

    fn snapshot_store_mut(&mut self) -> Option<&mut SnapshotStore> {
        Some(&mut self.snapshots)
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

fn state(world: &dyn WorldEditWorld, pos: IVec3) -> String {
    world
        .block_state(pos)
        .unwrap_or_else(|| "minecraft:air".to_owned())
}

fn set_selection(service: &mut WorldEditService, min: IVec3, max: IVec3) {
    service
        .sessions
        .selections
        .insert("alice".to_owned(), CuboidSelection::new(WORLD, min, max));
}

#[test]
fn snapshot_status_list_use_sel_before_after_and_restore() {
    let (mut service, dir) = service();
    let clock = Arc::new(AtomicU64::new(1_700_000_000));
    let mut world = SnapshotWorld::new(dir.path().join("snapshots"), Arc::clone(&clock));

    let sel = CuboidSelection::new(WORLD, IVec3::ZERO, IVec3::new(1, 0, 0));
    world.inner.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.inner.put(IVec3::new(1, 0, 0), "minecraft:dirt");

    // Empty status & list
    let status = exec_ok(&mut service, &mut world, "/snapshot");
    assert!(status.messages[0].contains("No snapshot selected"));
    let empty_list = exec_ok(&mut service, &mut world, "/snap list");
    assert!(empty_list.messages[0].contains("No snapshots available"));

    // Capture 3 snapshots at distinct timestamps
    let store = SnapshotStore::with_clock(
        dir.path().join("snapshots"),
        MutableClock {
            time: Arc::clone(&clock),
        },
    );
    store
        .capture(&mut world.inner, &sel, "snap_early")
        .expect("capture early");

    clock.store(1_700_086_400, Ordering::SeqCst);
    world.inner.put(IVec3::new(0, 0, 0), "minecraft:oak_planks");
    store
        .capture(&mut world.inner, &sel, "snap_mid")
        .expect("capture mid");

    clock.store(1_700_172_800, Ordering::SeqCst);
    world
        .inner
        .put(IVec3::new(0, 0, 0), "minecraft:diamond_block");
    store
        .capture(&mut world.inner, &sel, "snap_late")
        .expect("capture late");

    // /snapshot list
    let list = exec_ok(&mut service, &mut world, "/snapshot list -p 1");
    assert!(list.messages[0].contains("snap_early"));
    assert!(list.messages[0].contains("snap_mid"));
    assert!(list.messages[0].contains("snap_late"));
    assert!(exec(&mut service, &mut world, "/snapshot list -p 2").is_err());

    // /snapshot use <name> and latest
    exec_ok(&mut service, &mut world, "/snapshot use snap_early");
    assert_eq!(
        service
            .sessions
            .player("alice")
            .and_then(|p| p.selected_snapshot.as_deref()),
        Some("snap_early")
    );
    let status = exec_ok(&mut service, &mut world, "/snapshot");
    assert!(status.messages[0].contains("snap_early"));

    exec_ok(&mut service, &mut world, "/snapshot use latest");
    assert_eq!(
        service
            .sessions
            .player("alice")
            .and_then(|p| p.selected_snapshot.as_deref()),
        Some("snap_late")
    );

    // /snapshot sel <index>
    exec_ok(&mut service, &mut world, "/snapshot sel 2");
    assert_eq!(
        service
            .sessions
            .player("alice")
            .and_then(|p| p.selected_snapshot.as_deref()),
        Some("snap_mid")
    );
    assert!(exec(&mut service, &mut world, "/snapshot sel 0").is_err());
    assert!(exec(&mut service, &mut world, "/snapshot sel 99").is_err());

    // /snapshot before <date>
    exec_ok(&mut service, &mut world, "/snapshot before 1700086400");
    assert_eq!(
        service
            .sessions
            .player("alice")
            .and_then(|p| p.selected_snapshot.as_deref()),
        Some("snap_early")
    );
    assert!(exec(&mut service, &mut world, "/snapshot before 1600000000").is_err());

    // /snapshot after <date>
    exec_ok(&mut service, &mut world, "/snapshot after 1700000000");
    assert_eq!(
        service
            .sessions
            .player("alice")
            .and_then(|p| p.selected_snapshot.as_deref()),
        Some("snap_mid")
    );
    assert!(exec(&mut service, &mut world, "/snapshot after 1800000000").is_err());

    // /restore uses selected snapshot (snap_mid -> oak_planks) and records undo history
    set_selection(&mut service, IVec3::ZERO, IVec3::new(1, 0, 0));
    let restored = exec_ok(&mut service, &mut world, "/restore");
    assert_eq!(restored.blocks_changed, 1);
    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:oak_planks");

    // //undo reverts /restore back to diamond_block
    exec_ok(&mut service, &mut world, "//undo");
    assert_eq!(
        state(&world, IVec3::new(0, 0, 0)),
        "minecraft:diamond_block"
    );

    // //restore <explicit> restores snap_early -> stone
    let restored_explicit = exec_ok(&mut service, &mut world, "//restore snap_early");
    assert_eq!(restored_explicit.blocks_changed, 1);
    assert_eq!(state(&world, IVec3::new(0, 0, 0)), "minecraft:stone");
}

#[test]
fn snapshot_commands_report_unavailable_when_world_has_no_store() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(WORLD);
    set_selection(&mut service, IVec3::ZERO, IVec3::ZERO);

    assert!(matches!(
        exec(&mut service, &mut world, "/snapshot list"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
    assert!(matches!(
        exec(&mut service, &mut world, "/restore"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
}

#[test]
fn snapshot_before_and_after_accept_iso_dates() {
    let (mut service, dir) = service();
    // 2024-01-01T00:00:00Z = 1704067200
    let clock = Arc::new(AtomicU64::new(1_704_067_200));
    let mut world = SnapshotWorld::new(dir.path().join("snapshots"), Arc::clone(&clock));
    let sel = CuboidSelection::new(WORLD, IVec3::ZERO, IVec3::ZERO);
    world.inner.put(IVec3::ZERO, "minecraft:stone");

    let store = SnapshotStore::with_clock(
        dir.path().join("snapshots"),
        MutableClock {
            time: Arc::clone(&clock),
        },
    );
    store
        .capture(&mut world.inner, &sel, "jan_1")
        .expect("capture jan_1");

    exec_ok(&mut service, &mut world, "/snapshot before 2024-01-02");
    assert_eq!(
        service
            .sessions
            .player("alice")
            .and_then(|p| p.selected_snapshot.as_deref()),
        Some("jan_1")
    );
    exec_ok(&mut service, &mut world, "/snapshot after 2023-12-31");
    assert_eq!(
        service
            .sessions
            .player("alice")
            .and_then(|p| p.selected_snapshot.as_deref()),
        Some("jan_1")
    );
}

#[test]
fn superpickaxe_toggle_and_modes_update_session_state() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(WORLD);

    // Initial state: disabled, Single
    let initial = service.sessions.player_mut("alice").superpickaxe;
    assert!(!initial.enabled);
    assert_eq!(initial.mode, SuperPickaxeMode::Single);

    // /superpickaxe toggles enabled on, then /sp toggles off
    let on = exec_ok(&mut service, &mut world, "/superpickaxe");
    assert!(on.messages[0].contains("enabled"));
    assert!(
        service
            .sessions
            .player("alice")
            .expect("player")
            .superpickaxe
            .enabled
    );

    let off = exec_ok(&mut service, &mut world, "/sp");
    assert!(off.messages[0].contains("disabled"));
    assert!(
        !service
            .sessions
            .player("alice")
            .expect("player")
            .superpickaxe
            .enabled
    );

    // /superpickaxe area <range>
    exec_ok(&mut service, &mut world, "/pickaxe area 3");
    let state = service
        .sessions
        .player("alice")
        .expect("player")
        .superpickaxe;
    assert!(state.enabled);
    assert_eq!(state.mode, SuperPickaxeMode::Area { range: 3 });

    // /superpickaxe recursive <range> and recur alias
    exec_ok(&mut service, &mut world, "/superpickaxe recursive 4");
    let state = service
        .sessions
        .player("alice")
        .expect("player")
        .superpickaxe;
    assert!(state.enabled);
    assert_eq!(state.mode, SuperPickaxeMode::Recursive { range: 4 });

    exec_ok(&mut service, &mut world, "/sp recur 2");
    let state = service
        .sessions
        .player("alice")
        .expect("player")
        .superpickaxe;
    assert!(state.enabled);
    assert_eq!(state.mode, SuperPickaxeMode::Recursive { range: 2 });

    // /superpickaxe single
    exec_ok(&mut service, &mut world, "/superpickaxe single");
    let state = service
        .sessions
        .player("alice")
        .expect("player")
        .superpickaxe;
    assert!(state.enabled);
    assert_eq!(state.mode, SuperPickaxeMode::Single);

    // Validation errors
    assert!(exec(&mut service, &mut world, "/superpickaxe area").is_err());
    assert!(exec(&mut service, &mut world, "/superpickaxe area 0").is_err());
    assert!(exec(&mut service, &mut world, "/superpickaxe area 6").is_err());
    assert!(exec(&mut service, &mut world, "/superpickaxe recursive -1").is_err());
    assert!(exec(&mut service, &mut world, "/superpickaxe single extra").is_err());
    assert!(exec(&mut service, &mut world, "/superpickaxe unknown").is_err());
}

#[test]
fn snapshot_and_superpickaxe_completions_work() {
    let (service, _dir) = service();
    let snap_subs = service.complete("alice", "/snapshot ", &AllowAll);
    assert!(snap_subs.contains(&"list".to_owned()));
    assert!(snap_subs.contains(&"use".to_owned()));
    assert!(snap_subs.contains(&"sel".to_owned()));
    assert!(snap_subs.contains(&"before".to_owned()));
    assert!(snap_subs.contains(&"after".to_owned()));

    let sp_subs = service.complete("alice", "/superpickaxe ", &AllowAll);
    assert!(sp_subs.contains(&"single".to_owned()));
    assert!(sp_subs.contains(&"area".to_owned()));
    assert!(sp_subs.contains(&"recursive".to_owned()));
    assert!(sp_subs.contains(&"recur".to_owned()));
}
