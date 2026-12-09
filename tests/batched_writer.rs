//! The batched-writer path: the engine writes through `write_batch` once per
//! chunk batch (not per block), and a dense write leaves the same blocks and
//! NBT as the per-block path.

mod common;

use std::collections::BTreeSet;

use glam::IVec3;
use sunrise_worldedit::editor::EditEngine;
use sunrise_worldedit::world::PlatformCapabilities;
use sunrise_worldedit::*;

/// A host with a real batched writer: it never calls `set_block` and notifies
/// each touched chunk once.
struct BatchWorld {
    inner: MemoryWorld,
    batches: Vec<(i32, i32)>,
    blocks: Vec<IVec3>,
}

impl BatchWorld {
    fn new() -> Self {
        Self {
            inner: MemoryWorld::new(common::WORLD),
            batches: Vec::new(),
            blocks: Vec::new(),
        }
    }
}

impl MaskContext for BatchWorld {}

impl WorldEditWorld for BatchWorld {
    fn world_id(&self) -> &str {
        self.inner.world_id()
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        self.inner.block_state(pos)
    }

    fn block_nbt(&self, pos: IVec3) -> Option<Nbt> {
        self.inner.block_nbt(pos)
    }

    fn set_block(&mut self, pos: IVec3, _state: &str, _nbt: Option<&Nbt>) -> Result<()> {
        panic!("a batched host must not fall back to set_block at {pos}");
    }

    fn write_batch(&mut self, changes: &[BlockChange]) -> Result<usize> {
        let mut chunks = BTreeSet::new();
        for change in changes {
            let (state, nbt) = match &change.after {
                Some(after) => (after.state.as_str(), after.nbt.as_ref()),
                None => ("minecraft:air", None),
            };
            self.inner.set_block(change.pos, state, nbt)?;
            self.blocks.push(change.pos);
            chunks.insert(chunk_of(change.pos));
        }
        for chunk in chunks {
            self.batches.push(chunk);
            self.inner.notify_chunk(chunk, &[]);
        }
        Ok(changes.len())
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            batched_writes: true,
            ..PlatformCapabilities::BLOCKS_ONLY
        }
    }
}

/// A host without a batched writer: the default writes block by block.
struct SparseWorld {
    inner: MemoryWorld,
    set_calls: usize,
}

impl SparseWorld {
    fn new() -> Self {
        Self {
            inner: MemoryWorld::new(common::WORLD),
            set_calls: 0,
        }
    }
}

impl MaskContext for SparseWorld {}

impl WorldEditWorld for SparseWorld {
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
        self.set_calls += 1;
        self.inner.set_block(pos, state, nbt)
    }

    fn notify_chunk(&mut self, chunk: (i32, i32), positions: &[IVec3]) {
        self.inner.notify_chunk(chunk, positions);
    }
}

fn stone() -> BlockPattern {
    common::pat("minecraft:stone")
}

fn seed(world: &mut MemoryWorld, selection: &CuboidSelection) {
    for pos in selection.iter() {
        world.put(pos, "minecraft:air");
    }
    // A block with NBT inside the selection, to prove NBT survives either path.
    world.put_with_nbt(
        IVec3::new(1, 1, 1),
        "minecraft:chest",
        common::chest_nbt(IVec3::new(1, 1, 1), "minecraft:diamond"),
    );
}

#[test]
fn the_engine_writes_through_write_batch_once_per_chunk() {
    let mut world = BatchWorld::new();
    let selection = common::selection(IVec3::ZERO, IVec3::new(20, 1, 1));
    seed(&mut world.inner, &selection);
    let engine = EditEngine::new(1024);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert!(engine.advance(&mut world, &mut job, 1024));

    let chunks: BTreeSet<_> = world.batches.iter().copied().collect();
    assert_eq!(chunks, BTreeSet::from([(0, 0), (1, 0)]));
    assert_eq!(world.batches.len(), 2, "one write_batch call per chunk");
    assert_eq!(job.applied, (21 * 2 * 2) as usize);
}

#[test]
fn a_dense_write_leaves_the_same_blocks_and_nbt_as_the_per_block_path() {
    let selection = common::selection(IVec3::ZERO, IVec3::new(20, 1, 1));

    let mut batched = BatchWorld::new();
    seed(&mut batched.inner, &selection);
    let mut sparse = SparseWorld::new();
    seed(&mut sparse.inner, &selection);

    let engine = EditEngine::new(1024);
    let mut batched_job = engine
        .set(&mut batched, &selection, &stone(), "set")
        .expect("set");
    let mut sparse_job = engine
        .set(&mut sparse, &selection, &stone(), "set")
        .expect("set");
    assert!(engine.advance(&mut batched, &mut batched_job, 1024));
    assert!(engine.advance(&mut sparse, &mut sparse_job, 1024));

    for pos in selection.iter() {
        assert_eq!(
            batched.inner.block_state(pos),
            sparse.inner.block_state(pos),
            "state differs at {pos}"
        );
        assert_eq!(
            batched.inner.block_nbt(pos),
            sparse.inner.block_nbt(pos),
            "NBT differs at {pos}"
        );
    }
    assert_eq!(batched_job.applied, sparse_job.applied);
    assert_eq!(
        sparse.set_calls,
        (21 * 2 * 2) as usize,
        "the fallback is per block"
    );
}

#[test]
fn paste_carries_block_entity_nbt_through_either_writer() {
    // A clipboard whose cell carries block-entity NBT.
    let mut source = MemoryWorld::new(common::WORLD);
    source.put_with_nbt(
        IVec3::ZERO,
        "minecraft:chest",
        common::chest_nbt(IVec3::ZERO, "minecraft:diamond"),
    );
    let engine = EditEngine::default();
    let source_selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    let clipboard = engine
        .copy(&mut source, &source_selection)
        .expect("copy with NBT");

    let destination = IVec3::new(5, 0, 5);
    let mut batched = BatchWorld::new();
    let mut sparse = SparseWorld::new();
    for world in [&mut batched.inner, &mut sparse.inner] {
        world.put(destination, "minecraft:air");
    }
    let options = PasteOptions::default();

    let mut batched_job = engine
        .paste(
            &mut batched,
            &clipboard,
            destination,
            options.clone(),
            "paste",
        )
        .expect("paste");
    let mut sparse_job = engine
        .paste(&mut sparse, &clipboard, destination, options, "paste")
        .expect("paste");
    let mut batched_world = batched;
    let mut sparse_world = sparse;
    assert!(engine.advance(&mut batched_world, &mut batched_job, 1024));
    assert!(engine.advance(&mut sparse_world, &mut sparse_job, 1024));

    let batched_nbt = batched_world
        .inner
        .block_nbt(destination)
        .expect("NBT after a batched paste");
    let sparse_nbt = sparse_world
        .inner
        .block_nbt(destination)
        .expect("NBT after a per-block paste");
    assert_eq!(batched_nbt, sparse_nbt, "both writers keep the same NBT");
    assert_eq!(
        common::nbt_get_str(&batched_nbt, "CustomName").as_deref(),
        Some("minecraft:diamond")
    );
    assert_eq!(
        common::nbt_get_int(&batched_nbt, "x"),
        Some(destination.x),
        "the pasted block entity is moved to the destination"
    );
}

#[test]
fn the_sparse_path_still_notifies_each_chunk_once() {
    let mut world = SparseWorld::new();
    let selection = common::selection(IVec3::ZERO, IVec3::new(20, 0, 0));
    seed(&mut world.inner, &selection);
    let engine = EditEngine::new(1024);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert!(engine.advance(&mut world, &mut job, 1024));

    let chunks: BTreeSet<_> = world.inner.chunk_notifications.iter().copied().collect();
    assert_eq!(chunks, BTreeSet::from([(0, 0), (1, 0)]));
    assert_eq!(
        world.inner.chunk_notifications.len(),
        2,
        "one notification per chunk, got {:?}",
        world.inner.chunk_notifications
    );
}
