//! The editing engine: set/replace/walls/outline, clipboard, budgeted jobs,
//! chunk notifications and undo/redo history.

mod common;

use glam::IVec3;
use sunrise_worldedit::*;

fn world() -> MemoryWorld {
    MemoryWorld::new(common::WORLD)
}

fn stone() -> BlockPattern {
    common::pat("stone")
}

fn dirt() -> BlockPattern {
    common::pat("minecraft:dirt")
}

#[test]
fn set_fills_the_whole_cuboid() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "set")
        .expect("set");
    assert_eq!(job.history.len(), 27);
    common::run_job(&engine, &mut world, &mut job);
    assert!(job.done);

    assert_eq!(common::filled_positions(&world, &selection).len(), 27);
    for pos in selection.iter() {
        assert_eq!(
            world.block_state(pos).as_deref().map(common::state_name),
            Some("minecraft:stone"),
            "missing stone at {pos}"
        );
    }
}

#[test]
fn replace_only_touches_matching_blocks() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 2));

    for x in 0..3 {
        let state = if x % 2 == 0 {
            "minecraft:stone"
        } else {
            "minecraft:gold_block"
        };
        for z in 0..3 {
            world.put(IVec3::new(x, 0, z), state);
        }
    }

    let mask = common::mask("stone");
    let mut job = engine
        .replace(&mut world, &selection, Some(&mask), &dirt(), "replace")
        .expect("replace");
    common::run_job(&engine, &mut world, &mut job);

    for pos in selection.iter() {
        let name = world
            .block_state(pos)
            .map(|s| common::state_name(&s).to_owned())
            .unwrap_or_default();
        if pos.x % 2 == 0 {
            assert_eq!(
                name, "minecraft:dirt",
                "stone at {pos} should have been replaced"
            );
        } else {
            assert_eq!(
                name, "minecraft:gold_block",
                "gold at {pos} must be untouched"
            );
        }
    }
}

#[test]
fn replace_without_a_mask_skips_air() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");

    let mut job = engine
        .replace(&mut world, &selection, None, &dirt(), "replace")
        .expect("replace");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(
        world
            .block_state(IVec3::new(0, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    // The air cell stays absent/air; replace never creates blocks in air.
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 1)));
}

#[test]
fn walls_build_the_four_sides_but_not_the_lid() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);

    let mut job = engine
        .walls(&mut world, &selection, &stone(), "walls")
        .expect("walls");
    common::run_job(&engine, &mut world, &mut job);

    // Every y layer is a hollow ring: the four sides, not the interior.
    for y in 0..=2 {
        assert!(common::is_filled(&world, IVec3::new(0, y, 0)));
        assert!(common::is_filled(&world, IVec3::new(2, y, 1)));
        assert!(
            !common::is_filled(&world, IVec3::new(1, y, 1)),
            "interior at y={y}"
        );
    }
    // The lid and floor centres are not walls.
    assert!(!common::is_filled(&world, IVec3::new(1, 2, 1)));
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 1)));
}

#[test]
fn outline_builds_the_full_shell() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);

    let mut job = engine
        .outline(&mut world, &selection, &stone(), "outline")
        .expect("outline");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(
        common::filled_positions(&world, &selection).len(),
        26,
        "a 3x3x3 shell holds 26 blocks"
    );
    assert!(
        !common::is_filled(&world, IVec3::new(1, 1, 1)),
        "the centre stays empty"
    );
    assert!(
        common::is_filled(&world, IVec3::new(1, 2, 1)),
        "the lid centre is part of the shell"
    );
    assert!(
        common::is_filled(&world, IVec3::new(1, 0, 1)),
        "the floor centre is part of the shell"
    );
}

#[test]
fn weighted_set_only_uses_the_allowed_states() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    common::fill_air(&mut world, &selection);
    let pattern = common::pat("70%stone,30%cobblestone");

    let mut job = engine
        .set(&mut world, &selection, &pattern, "weighted")
        .expect("set");
    common::run_job(&engine, &mut world, &mut job);

    for pos in selection.iter() {
        let name = common::state_name(&world.block_state(pos).expect("block")).to_owned();
        assert!(
            name.ends_with("stone") || name.ends_with("cobblestone"),
            "block at {pos} was {name}"
        );
    }
}

#[test]
fn copy_and_paste_preserve_states_and_block_entity_nbt() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 1, 1));
    world.put(
        IVec3::new(0, 0, 0),
        "minecraft:oak_stairs[facing=east,half=bottom]",
    );
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    let chest = common::chest_nbt(IVec3::new(1, 1, 1), "treasure");
    world.put_with_nbt(
        IVec3::new(1, 1, 1),
        "minecraft:chest[facing=north]",
        chest.clone(),
    );

    let clipboard = engine.copy(&mut world, &selection).expect("copy");
    assert_eq!(clipboard.block.size, IVec3::new(2, 2, 2));
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(0, 0, 0))
            .map(common::state_name),
        Some("minecraft:oak_stairs")
    );
    assert!(
        clipboard
            .block
            .block_entity_at(IVec3::new(1, 1, 1))
            .is_some()
    );

    let destination = IVec3::new(10, 0, 0);
    common::fill_air(
        &mut world,
        &common::selection(destination, destination + IVec3::new(1, 1, 1)),
    );
    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            destination,
            PasteOptions::default(),
            "paste",
        )
        .expect("paste");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(
        world
            .block_state(destination)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:oak_stairs")
    );
    assert!(
        world
            .block_state(destination)
            .expect("stairs")
            .contains("facing=east")
    );
    assert_eq!(
        world
            .block_state(destination + IVec3::new(1, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    let pasted_nbt = world
        .block_nbt(destination + IVec3::new(1, 1, 1))
        .expect("chest nbt should be pasted");
    assert_eq!(
        common::nbt_get_str(&pasted_nbt, "id").as_deref(),
        Some("minecraft:chest")
    );
}

#[test]
fn paste_ignore_air_leaves_destination_air_alone() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");

    let clipboard = engine.copy(&mut world, &selection).expect("copy");
    let destination = IVec3::new(20, 0, 0);
    common::fill_air(
        &mut world,
        &common::selection(destination, destination + IVec3::new(1, 0, 0)),
    );
    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            destination,
            PasteOptions {
                ignore_air: true,
                ..PasteOptions::default()
            },
            "paste -a",
        )
        .expect("paste");
    common::run_job(&engine, &mut world, &mut job);

    assert!(common::is_filled(&world, destination));
    assert!(
        !common::is_filled(&world, destination + IVec3::new(1, 0, 0)),
        "ignore_air must not write air over the destination"
    );
}

#[test]
fn cut_copies_the_selection_and_empties_it() {
    let engine = EditEngine::default();
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 1));
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 1), "minecraft:dirt");

    let (mut job, clipboard) = engine.cut(&mut world, &selection, "cut").expect("cut");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(clipboard.block.size, IVec3::new(2, 1, 2));
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(0, 0, 0))
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert!(
        !common::is_filled(&world, IVec3::new(0, 0, 0)),
        "cut should leave air behind"
    );
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 1)));
}

#[test]
fn budgeted_job_applies_partially_then_finishes() {
    let engine = EditEngine::new(2);
    let mut world = world();
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 0, 1));
    common::fill_air(&mut world, &selection);
    assert_eq!(selection.volume(), 6);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "budget")
        .expect("set");
    assert!(!job.done, "a fresh job is unfinished");
    assert_eq!(job.applied, 0);
    assert_eq!(common::filled_positions(&world, &selection).len(), 0);

    let done = engine.advance(&mut world, &mut job, 2);
    assert!(!done, "the job is bigger than one budget");
    assert!(!job.done);
    assert_eq!(job.applied, 2);
    assert_eq!(common::filled_positions(&world, &selection).len(), 2);

    common::run_job(&engine, &mut world, &mut job);
    assert!(job.done);
    assert_eq!(job.applied, 6);
    assert_eq!(common::filled_positions(&world, &selection).len(), 6);
}

#[test]
fn chunk_notifications_are_grouped_once_per_chunk() {
    let engine = EditEngine::default();
    let mut world = world();
    // Span two chunks along x (chunk 0 and chunk 1).
    let selection = common::selection(IVec3::new(0, 0, 0), IVec3::new(20, 0, 0));
    common::fill_air(&mut world, &selection);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "notify")
        .expect("set");
    common::run_job(&engine, &mut world, &mut job);

    let mut chunks = world.chunk_notifications.clone();
    chunks.sort_unstable();
    chunks.dedup();
    assert_eq!(
        chunks,
        vec![(0, 0), (1, 0)],
        "both touched chunks are notified, got {:?}",
        world.chunk_notifications
    );
    let notifications = world.chunk_notifications.len();
    assert_eq!(
        notifications, 2,
        "one notification per chunk, got {:?}",
        world.chunk_notifications
    );
    assert!(!world.notified.is_empty());
}

#[test]
fn multi_step_history_undoes_and_redoes_in_order() {
    let engine = EditEngine::default();
    let mut world = world();
    let mut store = HistoryStore::new();
    let player = "alice";

    // Step 1: stone across a 2x1x1 area.
    let first = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &first);
    let mut job = engine
        .set(&mut world, &first, &stone(), "step1")
        .expect("set");
    common::run_job(&engine, &mut world, &mut job);
    let step1 = job.history.clone();
    assert_eq!(step1.len(), 2);
    assert!(
        step1
            .changes
            .iter()
            .all(|c| c.before.is_none()
                || c.before.as_ref().is_some_and(|b| common::is_air(&b.state)))
    );
    assert!(step1.changes.iter().all(|c| c.after.is_some()));
    store.record(player, step1);

    // Step 2: dirt over one of those cells.
    let second = common::selection(IVec3::ZERO, IVec3::ZERO);
    let mut job = engine
        .set(&mut world, &second, &dirt(), "step2")
        .expect("set");
    common::run_job(&engine, &mut world, &mut job);
    store.record(player, job.history.clone());

    assert_eq!(
        world
            .block_state(IVec3::ZERO)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    assert_eq!(store.get(player).expect("history").undo_len(), 2);

    // Undo step 2: dirt becomes stone again.
    let entry = store.pop_undo(player).expect("undo step2");
    let applied =
        apply_history_entry(&mut world, &entry, HistoryDirection::Undo, 1024).expect("undo");
    assert_eq!(applied, 1);
    store.push_redo(player, entry);
    assert_eq!(
        world
            .block_state(IVec3::ZERO)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );

    // Undo step 1: stone becomes air.
    let entry = store.pop_undo(player).expect("undo step1");
    apply_history_entry(&mut world, &entry, HistoryDirection::Undo, 1024).expect("undo");
    store.push_redo(player, entry);
    assert!(!common::is_filled(&world, IVec3::ZERO));
    assert!(!common::is_filled(&world, IVec3::new(1, 0, 0)));

    // Redo step 1, then step 2.
    let entry = store.pop_redo(player).expect("redo step1");
    apply_history_entry(&mut world, &entry, HistoryDirection::Redo, 1024).expect("redo");
    store.push_undo(player, entry);
    let entry = store.pop_redo(player).expect("redo step2");
    apply_history_entry(&mut world, &entry, HistoryDirection::Redo, 1024).expect("redo");
    store.push_undo(player, entry);

    assert_eq!(
        world
            .block_state(IVec3::ZERO)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    assert_eq!(
        world
            .block_state(IVec3::new(1, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn history_entry_records_before_and_after_snapshots() {
    let engine = EditEngine::default();
    let mut world = world();
    let pos = IVec3::new(3, 0, 3);
    world.put(pos, "minecraft:cobblestone");
    let selection = common::selection(pos, pos);

    let mut job = engine
        .set(&mut world, &selection, &stone(), "snapshot")
        .expect("set");
    common::run_job(&engine, &mut world, &mut job);

    let entry = &job.history;
    assert_eq!(entry.len(), 1);
    let change = &entry.changes[0];
    assert_eq!(change.pos, pos);
    assert_eq!(
        change.before.as_ref().map(|b| common::state_name(&b.state)),
        Some("minecraft:cobblestone")
    );
    assert_eq!(
        change.after.as_ref().map(|b| common::state_name(&b.state)),
        Some("minecraft:stone")
    );
}
