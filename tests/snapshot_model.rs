//! Integration tests for the snapshot storage foundation (Phase 1.7).

use std::collections::BTreeSet;
use std::fs;

use glam::IVec3;
use sunrise_core::nbt::JavaString;
use sunrise_worldedit::model::snapshot::{
    SnapshotClock, SnapshotId, SnapshotSlot, SnapshotStore, SnapshotTime,
};
use sunrise_worldedit::{
    BlockChange, CuboidSelection, MaskContext, MemoryWorld, Nbt, SelectionShape, StoredBlock,
    WorldEditError, WorldEditWorld, chunk_of,
};

const WORLD: &str = "test:world";

#[derive(Clone, Copy)]
struct FixedClock {
    tick: u64,
    time: u64,
}

impl SnapshotClock for FixedClock {
    fn now(&self) -> SnapshotTime {
        SnapshotTime {
            tick: self.tick,
            time: self.time,
        }
    }
}

fn store() -> (tempfile::TempDir, SnapshotStore) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = SnapshotStore::with_clock(
        dir.path().join("snapshots"),
        FixedClock {
            tick: 42,
            time: 1_700_000_000,
        },
    );
    (dir, store)
}

fn selection(a: IVec3, b: IVec3) -> CuboidSelection {
    CuboidSelection::new(WORLD, a, b)
}

fn chest_nbt(pos: IVec3) -> Nbt {
    Nbt::compound([
        ("id", Nbt::String(JavaString::from("minecraft:chest"))),
        ("x", Nbt::Int(pos.x)),
        ("y", Nbt::Int(pos.y)),
        ("z", Nbt::Int(pos.z)),
        ("CustomName", Nbt::String(JavaString::from("snapshot loot"))),
    ])
}

#[test]
fn round_trips_a_single_block_and_its_block_entity() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let pos = IVec3::new(1, 2, 3);
    let nbt = chest_nbt(pos);
    world.put_with_nbt(pos, "minecraft:chest[facing=north]", nbt.clone());

    let meta = store
        .capture(&mut world, &selection(pos, pos), "single")
        .expect("capture");
    assert_eq!(meta.id, SnapshotId(1));
    assert_eq!(meta.name, "single");
    assert_eq!(meta.world_id, WORLD);
    assert_eq!(meta.created_tick, 42);
    assert_eq!(meta.created_time, 1_700_000_000);
    assert_eq!(meta.min, pos);
    assert_eq!(meta.max, pos);
    assert_eq!(meta.block_count, 1);
    assert_eq!(meta.slot, SnapshotSlot::Before);
    assert!(meta.compressed_size > 8);

    let snapshot = store.load(meta.id).expect("load");
    assert_eq!(snapshot.shape, SelectionShape::Cuboid);
    assert_eq!(snapshot.palette, vec!["minecraft:chest[facing=north]"]);
    assert_eq!(snapshot.blocks, vec![(pos, 0)]);
    assert_eq!(
        snapshot.block_entities,
        vec![(pos, nbt.clone())],
        "block entity NBT must survive the palette payload"
    );
    assert_eq!(
        snapshot.stored_block_at(pos),
        Some(StoredBlock {
            state: "minecraft:chest[facing=north]".to_owned(),
            nbt: Some(nbt.clone()),
        })
    );

    world.put(pos, "minecraft:dirt");
    let changes = store.restore(&mut world, meta.id, None).expect("restore");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].pos, pos);
    assert_eq!(
        changes[0].before.as_ref().map(|block| block.state.as_str()),
        Some("minecraft:dirt")
    );
    assert_eq!(
        changes[0].after.as_ref().map(|block| block.state.as_str()),
        Some("minecraft:chest[facing=north]")
    );
    assert_eq!(
        world.block_state(pos).as_deref(),
        Some("minecraft:chest[facing=north]")
    );
    assert_eq!(world.block_nbt(pos), Some(nbt));

    let no_op = store
        .restore(&mut world, meta.id, None)
        .expect("restore again");
    assert!(
        no_op.is_empty(),
        "restoring an identical region records no changes"
    );
}

#[test]
fn round_trips_a_multi_chunk_region() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let a = IVec3::new(-17, -2, -17);
    let b = IVec3::new(2, 0, 2);
    world.put(a, "minecraft:stone");
    world.put(b, "minecraft:oak_log[axis=x]");
    world.put(IVec3::new(-1, 0, 0), "minecraft:glass");
    let selection = selection(a, b);

    let meta = store
        .capture(&mut world, &selection, "region")
        .expect("capture");
    assert_eq!(meta.block_count, selection.volume());
    assert_eq!(meta.min, a);
    assert_eq!(meta.max, b);

    let snapshot = store.load(meta.id).expect("load");
    let chunks = snapshot
        .blocks
        .iter()
        .map(|(pos, _)| chunk_of(*pos))
        .collect::<BTreeSet<_>>();
    assert_eq!(chunks.len(), 9, "the selection spans a 3x3 chunk grid");
    assert_eq!(snapshot.blocks.len() as u64, selection.volume());

    world.put(a, "minecraft:dirt");
    world.put(b, "minecraft:air");
    world.put(IVec3::new(-1, 0, 0), "minecraft:stone");

    let changes = store.restore(&mut world, meta.id, None).expect("restore");
    assert_eq!(changes.len(), 3);
    assert_eq!(world.block_state(a).as_deref(), Some("minecraft:stone"));
    assert_eq!(
        world.block_state(b).as_deref(),
        Some("minecraft:oak_log[axis=x]")
    );
    assert_eq!(
        world.block_state(IVec3::new(-1, 0, 0)).as_deref(),
        Some("minecraft:glass")
    );
}

#[test]
fn list_delete_and_rename_keep_ids_and_payloads() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let pos = IVec3::new(0, 0, 0);
    world.put(pos, "minecraft:stone");
    let selection = selection(pos, pos);

    let first = store
        .capture(&mut world, &selection, "alpha")
        .expect("first");
    let second = store
        .capture_slot(&mut world, &selection, "beta", SnapshotSlot::After)
        .expect("second");

    let listed = store.list().expect("list");
    assert_eq!(
        listed.iter().map(|meta| meta.id).collect::<Vec<_>>(),
        vec![first.id, second.id]
    );
    assert_eq!(listed[1].slot, SnapshotSlot::After);

    let renamed = store.rename(first.id, "renamed").expect("rename");
    assert_eq!(renamed.name, "renamed");
    assert_eq!(
        store.load(first.id).expect("load renamed").meta.name,
        "renamed"
    );
    assert_eq!(store.list().expect("list after rename")[0].name, "renamed");

    store.delete(second.id).expect("delete");
    assert_eq!(store.list().expect("list after delete").len(), 1);
    assert!(matches!(
        store.load(second.id),
        Err(WorldEditError::NotFound(_))
    ));
    assert!(!store.snapshot_path(second.id).exists());
}

#[test]
fn retention_removes_the_oldest_snapshots() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let pos = IVec3::new(0, 0, 0);
    world.put(pos, "minecraft:stone");
    let selection = selection(pos, pos);

    for name in ["a", "b", "c"] {
        store
            .capture(&mut world, &selection, name)
            .expect("capture");
    }
    let newest = store
        .capture_with_limit(&mut world, &selection, "d", SnapshotSlot::Before, 2)
        .expect("capture with limit");

    assert_eq!(newest.id, SnapshotId(4));
    let ids = store
        .list()
        .expect("list")
        .into_iter()
        .map(|meta| meta.id)
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![SnapshotId(3), SnapshotId(4)]);
    assert!(matches!(
        store.load(SnapshotId(1)),
        Err(WorldEditError::NotFound(_))
    ));
    assert!(!store.snapshot_path(SnapshotId(1)).exists());

    let pruned = store.prune(1).expect("prune");
    assert_eq!(pruned, vec![SnapshotId(3)]);
    assert_eq!(store.list().expect("list").len(), 1);
    assert!(store.prune(0).expect("zero disables retention").is_empty());
}

#[test]
fn rejects_truncated_and_corrupt_payloads() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let pos = IVec3::new(0, 0, 0);
    world.put(pos, "minecraft:stone");
    let meta = store
        .capture(&mut world, &selection(pos, pos), "broken")
        .expect("capture");
    let path = store.snapshot_path(meta.id);

    let bytes = fs::read(&path).expect("read payload");
    fs::write(&path, &bytes[..bytes.len() - 5]).expect("truncate");
    assert!(matches!(store.load(meta.id), Err(WorldEditError::Parse(_))));

    fs::write(&path, b"SWES\x01\x00\x00\x00not-gzip").expect("corrupt");
    assert!(matches!(
        store.load(meta.id),
        Err(WorldEditError::Parse(_) | WorldEditError::Io(_))
    ));

    fs::write(&path, b"nope").expect("too short");
    assert!(matches!(store.load(meta.id), Err(WorldEditError::Parse(_))));
}

#[test]
fn rejects_a_world_mismatch() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new("test:world_a");
    let pos = IVec3::new(0, 0, 0);
    world.put(pos, "minecraft:stone");
    let meta = store
        .capture(
            &mut world,
            &CuboidSelection::new("test:world_a", pos, pos),
            "mismatch",
        )
        .expect("capture");

    let mut other = MemoryWorld::new("test:world_b");
    let error = store
        .restore(&mut other, meta.id, None)
        .expect_err("restoring into another world must fail");
    assert!(
        matches!(error, WorldEditError::Parse(message) if message.contains("belongs to world"))
    );

    let error = store
        .capture(
            &mut world,
            &CuboidSelection::new("test:world_b", pos, pos),
            "wrong selection",
        )
        .expect_err("capturing another world's selection must fail");
    assert!(matches!(error, WorldEditError::Parse(_)));
}

#[test]
fn restore_returns_exact_history_compatible_changes() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let first = IVec3::new(0, 0, 0);
    let second = IVec3::new(1, 0, 1);
    world.put(first, "minecraft:stone");
    world.put(second, "minecraft:dirt");
    let meta = store
        .capture(&mut world, &selection(first, second), "exact")
        .expect("capture");

    world.put(first, "minecraft:dirt");
    world.put(second, "minecraft:air");
    let changes = store.restore(&mut world, meta.id, None).expect("restore");

    assert_eq!(
        changes,
        vec![
            BlockChange {
                pos: first,
                before: Some(StoredBlock {
                    state: "minecraft:dirt".to_owned(),
                    nbt: None,
                }),
                after: Some(StoredBlock {
                    state: "minecraft:stone".to_owned(),
                    nbt: None,
                }),
            },
            BlockChange {
                pos: second,
                before: Some(StoredBlock {
                    state: "minecraft:air".to_owned(),
                    nbt: None,
                }),
                after: Some(StoredBlock {
                    state: "minecraft:dirt".to_owned(),
                    nbt: None,
                }),
            },
        ]
    );
    assert_eq!(world.block_state(first).as_deref(), Some("minecraft:stone"));
    assert_eq!(world.block_state(second).as_deref(), Some("minecraft:dirt"));
}

#[test]
fn index_is_written_in_deterministic_id_order() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let pos = IVec3::new(3, 4, 5);
    world.put(pos, "minecraft:stone");
    let selection = selection(pos, pos);

    let first = store
        .capture(&mut world, &selection, "first")
        .expect("first");
    let second = store
        .capture(&mut world, &selection, "second")
        .expect("second");
    let third = store
        .capture(&mut world, &selection, "third")
        .expect("third");

    let text = fs::read_to_string(store.index_path()).expect("read index");
    let first_at = text.find("id = 1").expect("id 1");
    let second_at = text.find("id = 2").expect("id 2");
    let third_at = text.find("id = 3").expect("id 3");
    assert!(first_at < second_at && second_at < third_at);

    store.rename(second.id, "renamed").expect("rename");
    let rewritten = fs::read_to_string(store.index_path()).expect("read rewritten index");
    assert!(rewritten.contains("name = \"renamed\""));
    assert!(rewritten.find("id = 1") < rewritten.find("id = 2"));
    assert!(rewritten.find("id = 2") < rewritten.find("id = 3"));
    assert_eq!(
        store
            .list()
            .expect("list")
            .into_iter()
            .map(|meta| meta.id)
            .collect::<Vec<_>>(),
        vec![first.id, second.id, third.id]
    );
}

#[test]
fn pairs_before_and_after_images_by_name() {
    let (_dir, store) = store();
    let mut world = MemoryWorld::new(WORLD);
    let pos = IVec3::new(0, 0, 0);
    world.put(pos, "minecraft:stone");
    let selection = selection(pos, pos);

    let before = store
        .capture(&mut world, &selection, "paired")
        .expect("before");
    world.put(pos, "minecraft:dirt");
    let after = store
        .capture_slot(&mut world, &selection, "paired", SnapshotSlot::After)
        .expect("after");

    let pair = store.pair("paired").expect("pair").expect("both images");
    assert_eq!(pair.before.id, before.id);
    assert_eq!(pair.after.id, after.id);
    assert!(store.pair("missing").expect("pair missing").is_none());

    let changes = store.diff(pair.before.id, pair.after.id).expect("diff");
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].pos, pos);
    assert_eq!(
        changes[0].before.as_ref().map(|block| block.state.as_str()),
        Some("minecraft:stone")
    );
    assert_eq!(
        changes[0].after.as_ref().map(|block| block.state.as_str()),
        Some("minecraft:dirt")
    );

    let resolved = store
        .resolve_slot(SnapshotSlot::After)
        .expect("resolve after");
    assert_eq!(resolved, after.id);
}

#[test]
fn capture_reports_unloaded_chunks_instead_of_skipping_them() {
    let (_dir, store) = store();
    let pos = IVec3::new(0, 0, 0);
    let mut gate = ChunkGate {
        inner: MemoryWorld::new(WORLD),
        loaded: Vec::new(),
    };
    gate.inner.put(pos, "minecraft:stone");

    let error = store
        .capture(&mut gate, &selection(pos, pos), "unloaded")
        .expect_err("an unloaded chunk must fail capture");
    assert!(matches!(error, WorldEditError::ChunkNotLoaded((0, 0))));
}

struct ChunkGate {
    inner: MemoryWorld,
    loaded: Vec<(i32, i32)>,
}

impl MaskContext for ChunkGate {}

impl WorldEditWorld for ChunkGate {
    fn world_id(&self) -> &str {
        self.inner.world_id()
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        if self.loaded.contains(&chunk_of(pos)) {
            self.inner.block_state(pos)
        } else {
            None
        }
    }

    fn block_nbt(&self, pos: IVec3) -> Option<Nbt> {
        if self.loaded.contains(&chunk_of(pos)) {
            self.inner.block_nbt(pos)
        } else {
            None
        }
    }

    fn set_block(
        &mut self,
        pos: IVec3,
        state: &str,
        nbt: Option<&Nbt>,
    ) -> sunrise_worldedit::Result<()> {
        self.inner.set_block(pos, state, nbt)
    }

    fn is_chunk_loaded(&self, chunk: (i32, i32)) -> bool {
        self.loaded.contains(&chunk)
    }
}
