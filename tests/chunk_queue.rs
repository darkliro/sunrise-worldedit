//! Chunk-readiness job state: a job waits for its chunks, then builds and
//! applies once; refusals and timeouts are typed errors, never partial skips.

mod common;

use std::collections::BTreeSet;

use glam::IVec3;
use sunrise_worldedit::editor::{EditEngine, EditJob, JobPhase};
use sunrise_worldedit::world::{ChunkReadiness, PlatformCapabilities};
use sunrise_worldedit::*;

/// How the fake host answers chunk requests.
#[derive(Clone, Copy, Debug)]
enum Readiness {
    /// Pending for the first `n` polls, then ready.
    ReadyAfter(u32),
    /// Pending until `fail_at`, then a permanent refusal.
    PendingThenFail(u32),
}

/// A world whose chunks become editable after a number of polls.
struct StagedWorld {
    inner: MemoryWorld,
    id: &'static str,
    readiness: Readiness,
    polls: u32,
    writes: usize,
    polls_after_mismatch: Option<usize>,
    released: Vec<(i32, i32)>,
}

impl StagedWorld {
    fn new(id: &'static str, readiness: Readiness) -> Self {
        Self {
            inner: MemoryWorld::new(id),
            id,
            readiness,
            polls: 0,
            writes: 0,
            polls_after_mismatch: None,
            released: Vec::new(),
        }
    }
}

impl MaskContext for StagedWorld {}

impl WorldEditWorld for StagedWorld {
    fn world_id(&self) -> &str {
        self.id
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        self.inner.block_state(pos)
    }

    fn block_nbt(&self, pos: IVec3) -> Option<Nbt> {
        self.inner.block_nbt(pos)
    }

    fn set_block(&mut self, pos: IVec3, state: &str, nbt: Option<&Nbt>) -> Result<()> {
        self.writes += 1;
        self.inner.set_block(pos, state, nbt)
    }

    fn is_chunk_loaded(&self, _chunk: (i32, i32)) -> bool {
        false
    }

    fn ensure_chunks(&mut self, chunks: &[(i32, i32)]) -> ChunkReadiness {
        self.polls += 1;
        if let Some(seen) = self.polls_after_mismatch {
            assert_eq!(
                self.polls, seen as u32,
                "a job for another world must not poll this one"
            );
        }
        match self.readiness {
            Readiness::ReadyAfter(ready) if self.polls >= ready => ChunkReadiness::Ready,
            Readiness::ReadyAfter(_) => ChunkReadiness::Pending(chunks.to_vec()),
            Readiness::PendingThenFail(fail_at) if self.polls >= fail_at => ChunkReadiness::Failed(
                chunks
                    .iter()
                    .map(|&chunk| (chunk, "generation failed".to_owned()))
                    .collect(),
            ),
            Readiness::PendingThenFail(_) => ChunkReadiness::Pending(chunks.to_vec()),
        }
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

fn stone() -> BlockPattern {
    common::pat("minecraft:stone")
}

fn seed_air(world: &mut StagedWorld, selection: &CuboidSelection) {
    for pos in selection.iter() {
        world.inner.put(pos, "minecraft:air");
    }
}

#[test]
fn a_job_waits_for_its_chunks_and_applies_once() {
    let mut world = StagedWorld::new(common::WORLD, Readiness::ReadyAfter(4));
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 1));
    seed_air(&mut world, &selection);
    let engine = EditEngine::new(64);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert!(
        job.history.is_empty(),
        "nothing is read before the chunks are ready"
    );
    assert!(matches!(job.phase, JobPhase::WaitingForChunks { .. }));
    assert_eq!(world.writes, 0);

    // Polls one and two are still pending: no builder ran, nothing was written.
    assert!(!engine.advance(&mut world, &mut job, 64));
    assert!(!engine.advance(&mut world, &mut job, 64));
    assert_eq!(world.writes, 0);
    assert!(job.history.is_empty());
    assert!(job.error.is_none());

    // The third poll is ready: the job builds and applies.
    assert!(engine.advance(&mut world, &mut job, 64));
    assert!(job.done);
    assert_eq!(job.applied, 6);
    assert_eq!(job.history.changes.len(), 6);
    assert_eq!(world.writes, 6);
    assert_eq!(
        common::filled_positions(&world, &selection).len(),
        6,
        "every cell of the selection is written"
    );

    // The request is released once the job leaves the waiting phase.
    let released: BTreeSet<_> = world.released.iter().copied().collect();
    assert_eq!(released, BTreeSet::from([(0, 0)]));

    // A finished job is not applied a second time.
    assert!(engine.advance(&mut world, &mut job, 64));
    assert_eq!(world.writes, 6);
}

#[test]
fn a_chunk_that_never_arrives_times_out_without_writing() {
    let mut world = StagedWorld::new(common::WORLD, Readiness::ReadyAfter(u32::MAX));
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 1));
    seed_air(&mut world, &selection);
    let mut engine = EditEngine::new(64);
    engine.chunk_timeout_ticks = 3;

    let mut job = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert!(!engine.advance(&mut world, &mut job, 64));
    assert!(!engine.advance(&mut world, &mut job, 64));
    assert_eq!(world.writes, 0);

    assert!(
        engine.advance(&mut world, &mut job, 64),
        "the job stops at the deadline"
    );
    assert!(job.done);
    assert_eq!(world.writes, 0, "a timed-out job writes nothing");
    assert!(
        job.history.is_empty(),
        "no history entry for a job that never ran"
    );
    match &job.error {
        Some(WorldEditError::ChunkTimeout { chunks }) => assert_eq!(*chunks, vec![(0, 0)]),
        other => panic!("expected ChunkTimeout, got {other:?}"),
    }
    assert!(world.released.contains(&(0, 0)), "the request is released");
}

#[test]
fn a_refused_chunk_is_a_typed_error_and_writes_nothing() {
    let mut world = StagedWorld::new(common::WORLD, Readiness::PendingThenFail(3));
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 1));
    seed_air(&mut world, &selection);
    let engine = EditEngine::new(64);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert!(!engine.advance(&mut world, &mut job, 64));
    assert!(engine.advance(&mut world, &mut job, 64));

    assert!(job.done);
    assert_eq!(world.writes, 0);
    assert!(job.history.is_empty());
    match &job.error {
        Some(WorldEditError::ChunkUnavailable(failed)) => {
            assert_eq!(failed.len(), 1);
            assert_eq!(failed[0].0, (0, 0));
        }
        other => panic!("expected ChunkUnavailable, got {other:?}"),
    }
    assert!(world.released.contains(&(0, 0)));
}

#[test]
fn a_job_waits_for_a_ready_host_and_writes_nothing_elsewhere() {
    let mut world = StagedWorld::new(common::WORLD, Readiness::ReadyAfter(2));
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    seed_air(&mut world, &selection);
    let engine = EditEngine::new(64);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert!(matches!(job.phase, JobPhase::WaitingForChunks { .. }));
    let polls_before = world.polls;

    // A different dimension must not advance (or even poll) the job.
    let mut other = StagedWorld::new("other:world", Readiness::ReadyAfter(1));
    other.polls_after_mismatch = Some(0);
    assert!(!engine.advance(&mut other, &mut job, 64));
    assert_eq!(
        other.polls, 0,
        "the other world is not asked about this job"
    );
    assert_eq!(other.writes, 0);
    assert_eq!(world.polls, polls_before);
    assert!(matches!(job.phase, JobPhase::WaitingForChunks { .. }));

    // Its own world still finishes it.
    assert!(engine.advance(&mut world, &mut job, 64));
    assert!(job.done);
    assert_eq!(job.applied, 4);
}

/// A job whose write fails reports the error instead of dropping it.
struct FailingWorld {
    inner: MemoryWorld,
}

impl MaskContext for FailingWorld {}

impl WorldEditWorld for FailingWorld {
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
        if pos.x == 1 {
            return Err(WorldEditError::Parse("bad block".to_owned()));
        }
        self.inner.set_block(pos, state, nbt)
    }
}

#[test]
fn a_write_error_stops_the_job_and_is_recorded() {
    let mut world = FailingWorld {
        inner: MemoryWorld::new(common::WORLD),
    };
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 0));
    for pos in selection.iter() {
        world.inner.put(pos, "minecraft:air");
    }
    let engine = EditEngine::new(64);

    let mut job: EditJob = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert!(engine.advance(&mut world, &mut job, 64));
    assert!(job.done);
    assert!(matches!(job.error, Some(WorldEditError::Parse(_))));
    assert!(
        job.history.is_empty(),
        "a failed edit has no undo entry for changes that never landed"
    );
}
