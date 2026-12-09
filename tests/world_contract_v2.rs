//! Tests for the Phase-0 world boundary v2 defaults.

mod common;

use glam::{IVec3, Vec3};
use sunrise_worldedit::types::{BiomeId, EntitySnapshot};
use sunrise_worldedit::world::{ChunkReadiness, PlatformCapabilities};
use sunrise_worldedit::*;

#[test]
fn memory_world_reports_entity_and_biome_capabilities() {
    let world = MemoryWorld::new(common::WORLD);
    let caps = world.capabilities();
    assert!(caps.blocks);
    assert!(caps.entities);
    assert!(caps.biomes);
    assert!(caps.batched_writes);
    assert!(!caps.chunk_loading);
}

#[test]
fn memory_world_round_trips_entities_and_biomes() {
    let mut world = MemoryWorld::new(common::WORLD);
    let id = world.put_entity(EntitySnapshot {
        id: None,
        pos: Vec3::new(1.5, 64.0, 2.5),
        nbt: Nbt::compound([("id", common::nbt_str("minecraft:pig"))]),
    });
    let bounds = common::selection(IVec3::ZERO, IVec3::new(3, 65, 3));
    let entities = world.entities_in(&bounds).expect("entities");
    assert_eq!(entities.len(), 1);
    assert_eq!(entities[0].id, Some(id));

    assert!(world.remove_entity(id).expect("remove"));
    assert!(world.entities_in(&bounds).expect("entities").is_empty());

    let biome = BiomeId::new("minecraft:plains");
    assert!(world.set_biome(IVec3::new(1, 64, 1), &biome).expect("set"));
    assert_eq!(world.biome_at(IVec3::new(1, 64, 1)), Some(biome));
}

#[test]
fn capabilities_require_returns_typed_error() {
    let caps = PlatformCapabilities::BLOCKS_ONLY;
    assert!(caps.require("entities", caps.entities).is_err());
    assert!(PlatformCapabilities::FULL.require("entities", true).is_ok());
}

/// A host that cannot load chunks and has one unloaded chunk.
struct UnloadedWorld {
    inner: MemoryWorld,
}

impl MaskContext for UnloadedWorld {}

impl WorldEditWorld for UnloadedWorld {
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

    fn is_chunk_loaded(&self, _chunk: (i32, i32)) -> bool {
        false
    }
}

#[test]
fn ensure_chunks_fails_when_the_host_cannot_load() {
    let mut world = UnloadedWorld {
        inner: MemoryWorld::new(common::WORLD),
    };
    match world.ensure_chunks(&[(0, 0), (1, 2)]) {
        ChunkReadiness::Failed(missing) => assert_eq!(missing.len(), 2),
        other => panic!("expected Failed, got {other:?}"),
    }
}
