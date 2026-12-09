//! The chunk-readiness command loop: a small edit whose chunks are still
//! loading is queued even in fast mode, a timed-out or failed queued job
//! surfaces its error without history, and disconnecting releases held tickets.

mod common;

use std::collections::HashSet;

use glam::{IVec3, Vec3};
use sunrise_worldedit::config::WorldEditConfig;
use sunrise_worldedit::world::PlatformCapabilities;
use sunrise_worldedit::*;

struct NullParticles;

impl ParticleSink for NullParticles {
    fn particle(&mut self, _kind: &str, _pos: Vec3) {}
}

/// A host with async chunk loading, selectable failures and ticket recording.
struct StagedWorld {
    inner: MemoryWorld,
    id: String,
    pending_chunks: HashSet<(i32, i32)>,
    fail_writes: bool,
    released: Vec<(i32, i32)>,
}

impl StagedWorld {
    fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            inner: MemoryWorld::new(id.clone()),
            id,
            pending_chunks: HashSet::new(),
            fail_writes: false,
            released: Vec::new(),
        }
    }

    fn seed_air(&mut self, min: IVec3, max: IVec3) {
        for pos in CuboidSelection::new(&self.id, min, max).iter() {
            self.inner.put(pos, "minecraft:air");
        }
    }
}

impl MaskContext for StagedWorld {}

impl WorldEditWorld for StagedWorld {
    fn world_id(&self) -> &str {
        &self.id
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        self.inner.block_state(pos)
    }

    fn block_nbt(&self, pos: IVec3) -> Option<Nbt> {
        self.inner.block_nbt(pos)
    }

    fn set_block(&mut self, pos: IVec3, state: &str, nbt: Option<&Nbt>) -> Result<()> {
        if self.fail_writes {
            return Err(WorldEditError::Parse("write failed".to_owned()));
        }
        self.inner.set_block(pos, state, nbt)
    }

    fn is_chunk_loaded(&self, chunk: (i32, i32)) -> bool {
        !self.pending_chunks.contains(&chunk)
    }

    fn release_chunks(&mut self, chunks: &[(i32, i32)]) {
        self.released.extend_from_slice(chunks);
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            chunk_loading: true,
            ..PlatformCapabilities::BLOCKS_ONLY
        }
    }
}

fn exec(
    service: &mut WorldEditService,
    player: &str,
    command: &str,
    world: &mut dyn WorldEditWorld,
) -> Result<CommandResponse> {
    let mut sink: Vec<String> = Vec::new();
    service.execute(player, command, &AllowAll, world, &mut sink)
}

fn exec_ok(
    service: &mut WorldEditService,
    player: &str,
    command: &str,
    world: &mut dyn WorldEditWorld,
) -> CommandResponse {
    exec(service, player, command, world)
        .unwrap_or_else(|e| panic!("command {command:?} failed: {e}"))
}

#[test]
fn small_edit_with_pending_chunks_queues_even_in_fast_mode_and_applies_once_ready() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut service = WorldEditService::with_config(WorldEditConfig {
        modules_dir: dir.path().to_path_buf(),
        fast: true,
        ..WorldEditConfig::default()
    });
    let mut world = StagedWorld::new("test:world");
    world.pending_chunks.insert((0, 0));
    world.seed_air(IVec3::ZERO, IVec3::ZERO);
    service.set_selection(
        "alice",
        CuboidSelection::new("test:world", IVec3::ZERO, IVec3::ZERO),
    );

    let response = exec_ok(&mut service, "alice", "//set stone", &mut world);
    assert_eq!(response.messages, vec!["Queued edit (waiting for 1 chunk)"]);
    assert_eq!(
        service.pending.len(),
        1,
        "fast mode still queues a deferred job"
    );
    assert!(
        !common::is_filled(&world, IVec3::ZERO),
        "nothing is written before the chunk is ready"
    );

    world.pending_chunks.clear();
    let mut sink = NullParticles;
    let written = service.tick_world(0, &mut world, &mut sink);
    assert_eq!(written, 1);
    assert!(common::is_filled(&world, IVec3::ZERO));
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 1);
    assert_eq!(world.released, vec![(0, 0)]);
    assert!(service.pending.is_empty());
}

#[test]
fn timed_out_job_uses_config_timeout_surfaces_error_and_skips_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut service = WorldEditService::with_config(WorldEditConfig {
        modules_dir: dir.path().to_path_buf(),
        chunk_load_timeout_ticks: 3,
        ..WorldEditConfig::default()
    });
    assert_eq!(service.engine.chunk_timeout_ticks, 3);

    let mut world = StagedWorld::new("test:world");
    world.pending_chunks.insert((0, 0));
    world.seed_air(IVec3::ZERO, IVec3::ZERO);
    service.set_selection(
        "alice",
        CuboidSelection::new("test:world", IVec3::ZERO, IVec3::ZERO),
    );
    exec_ok(&mut service, "alice", "//set stone", &mut world);
    assert_eq!(service.pending.len(), 1);

    let mut sink = NullParticles;
    let mut errors: Vec<(String, WorldEditError)> = Vec::new();
    for tick in 0..3 {
        service.tick_world_reporting(tick, &mut world, &mut sink, |player, error| {
            errors.push((player.to_owned(), error.clone()));
        });
    }

    assert_eq!(errors.len(), 1, "the timeout is reported exactly once");
    assert_eq!(errors[0].0, "alice");
    assert!(
        matches!(&errors[0].1, WorldEditError::ChunkTimeout { chunks } if chunks == &vec![(0, 0)]),
        "expected ChunkTimeout, got {:?}",
        errors[0].1
    );
    assert!(
        service.take_job_errors().is_empty(),
        "the callback drained it"
    );
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 0);
    assert!(
        world.released.contains(&(0, 0)),
        "the timed-out request is released"
    );
}

#[test]
fn write_failure_in_tick_world_surfaces_error_and_skips_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut service = WorldEditService::with_config(WorldEditConfig {
        modules_dir: dir.path().to_path_buf(),
        budget_per_tick: 1,
        ..WorldEditConfig::default()
    });

    let mut world = StagedWorld::new("test:world");
    world.seed_air(IVec3::ZERO, IVec3::new(1, 0, 0));
    world.fail_writes = true;
    service.set_selection(
        "alice",
        CuboidSelection::new("test:world", IVec3::ZERO, IVec3::new(1, 0, 0)),
    );
    assert_eq!(
        exec_ok(&mut service, "alice", "//set stone", &mut world).messages,
        vec!["Queued 2 blocks"]
    );

    let mut sink = NullParticles;
    let written = service.tick_world(0, &mut world, &mut sink);
    assert_eq!(written, 0, "the failed write landed nothing");

    let errors = service.take_job_errors();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, "alice");
    assert!(matches!(errors[0].1, WorldEditError::Parse(_)));
    assert_eq!(service.sessions.history_mut("alice").undo_len(), 0);
    assert!(service.pending.is_empty(), "the failed job is not retried");
}

#[test]
fn disconnect_releases_held_chunk_tickets_immediately_and_deferred() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut service = WorldEditService::new(dir.path());

    let mut world_a = StagedWorld::new("test:a");
    let mut world_b = StagedWorld::new("test:b");
    world_a.pending_chunks.insert((0, 0));
    world_b.pending_chunks.insert((0, 0));
    world_a.seed_air(IVec3::ZERO, IVec3::ZERO);
    world_b.seed_air(IVec3::ZERO, IVec3::ZERO);

    service.set_selection(
        "alice",
        CuboidSelection::new("test:a", IVec3::ZERO, IVec3::ZERO),
    );
    exec_ok(&mut service, "alice", "//set stone", &mut world_a);
    service.set_selection(
        "alice",
        CuboidSelection::new("test:b", IVec3::ZERO, IVec3::ZERO),
    );
    exec_ok(&mut service, "alice", "//set stone", &mut world_b);
    assert_eq!(service.pending.len(), 2);

    // The world-aware disconnect releases its own ticket and defers the other.
    service.on_disconnect_with_world("alice", &mut world_a);
    assert_eq!(world_a.released, vec![(0, 0)]);
    assert!(
        world_b.released.is_empty(),
        "the other world's ticket is not released early"
    );
    assert!(service.pending.is_empty());

    // A plain disconnect has no world handle, so it always defers.
    service.set_selection(
        "bob",
        CuboidSelection::new("test:b", IVec3::ZERO, IVec3::ZERO),
    );
    exec_ok(&mut service, "bob", "//set stone", &mut world_b);
    service.on_disconnect("bob");
    assert!(service.pending.is_empty());
    assert!(
        world_b.released.is_empty(),
        "nothing is released without a tick"
    );

    // Ticking the owning world flushes every ticket deferred for it.
    let mut sink = NullParticles;
    service.tick_world(0, &mut world_b, &mut sink);
    assert_eq!(
        world_b
            .released
            .iter()
            .filter(|&&chunk| chunk == (0, 0))
            .count(),
        2
    );
}
