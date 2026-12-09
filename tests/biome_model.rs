//! Tests for the Phase-1.3 biome lattice model.

mod common;

use glam::IVec3;
use sunrise_worldedit::model::biome::{BiomeChange, BiomeFlip, BiomeGrid, BiomePasteOptions};
use sunrise_worldedit::types::{BiomeId, Rotation};
use sunrise_worldedit::{MemoryWorld, WorldEditError, WorldEditWorld};

fn biome(name: &str) -> BiomeId {
    BiomeId::new(name)
}

/// Seed every block of `selection` with a distinct biome derived from `prefix`.
fn seed(
    world: &mut MemoryWorld,
    selection: &sunrise_worldedit::types::CuboidSelection,
    prefix: &str,
) {
    for pos in selection.iter() {
        world.put_biome(pos, format!("{prefix}:{}_{}_{}", pos.x, pos.y, pos.z));
    }
}

#[test]
fn capture_2x2x2_samples_every_cell_in_x_then_z_then_y_order() {
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(4, 60, -2), IVec3::new(5, 61, -1));
    seed(&mut world, &selection, "src");

    let grid = BiomeGrid::capture(&world, &selection).expect("capture");
    assert_eq!(grid.size, IVec3::new(2, 2, 2));
    assert_eq!(grid.volume(), 8);
    let names: Vec<&str> = grid.iter().map(|(_, id)| id.as_str()).collect();
    assert_eq!(
        names,
        [
            "src:4_60_-2",
            "src:5_60_-2",
            "src:4_60_-1",
            "src:5_60_-1",
            "src:4_61_-2",
            "src:5_61_-2",
            "src:4_61_-1",
            "src:5_61_-1",
        ]
    );
}

#[test]
fn paste_2x2x2_returns_ordered_changes_and_new_state() {
    let mut source_world = MemoryWorld::new(common::WORLD);
    let source_sel = common::selection(IVec3::ZERO, IVec3::new(1, 1, 1));
    seed(&mut source_world, &source_sel, "src");
    let grid = BiomeGrid::capture(&source_world, &source_sel).expect("capture");

    let mut target_world = MemoryWorld::new(common::WORLD);
    let target_min = IVec3::new(10, 70, 10);
    let target_sel = common::selection(target_min, target_min + IVec3::new(1, 1, 1));
    for pos in target_sel.iter() {
        target_world.put_biome(pos, "old:biome");
    }

    let paste = BiomeGrid::paste(
        &mut target_world,
        target_min,
        &grid,
        &BiomePasteOptions::default(),
    )
    .expect("paste");

    assert_eq!(paste.changed, 8);
    assert_eq!(paste.changes.len(), 8);
    let positions: Vec<IVec3> = paste.changes.iter().map(|change| change.pos).collect();
    let expected: Vec<IVec3> = grid.iter().map(|(local, _)| target_min + local).collect();
    assert_eq!(positions, expected);
    assert!(
        paste
            .changes
            .iter()
            .all(|change| change.before == Some(biome("old:biome")))
    );

    for (local, expected) in grid.iter() {
        assert_eq!(
            target_world.biome_at(target_min + local).as_ref(),
            Some(expected)
        );
    }
}

#[test]
fn single_cell_and_negative_coordinates_round_trip() {
    let mut world = MemoryWorld::new(common::WORLD);
    let pos = IVec3::new(-7, -12, -3);
    world.put_biome(pos, "test:cold");
    let selection = common::selection(pos, pos);

    let grid = BiomeGrid::capture(&world, &selection).expect("capture");
    assert_eq!(grid.size, IVec3::ONE);
    assert_eq!(grid.get(IVec3::ZERO), Some(&biome("test:cold")));

    let mut target = MemoryWorld::new(common::WORLD);
    let target_pos = IVec3::new(-30, -20, -40);
    let paste = BiomeGrid::paste(
        &mut target,
        target_pos,
        &grid,
        &BiomePasteOptions::default(),
    )
    .expect("paste");
    assert_eq!(paste.changed, 1);
    assert_eq!(paste.changes[0].pos, target_pos);
    assert_eq!(paste.changes[0].before, None);
    assert_eq!(target.biome_at(target_pos), Some(biome("test:cold")));
}

#[test]
fn paste_writes_nothing_in_preview_but_reports_changes() {
    let grid = BiomeGrid::filled(IVec3::new(2, 1, 1), "test:warm").expect("grid");
    let mut world = MemoryWorld::new(common::WORLD);
    let target = IVec3::new(3, 4, 5);
    world.put_biome(target, "test:cold");
    world.put_biome(target + IVec3::X, "test:warm");

    let paste = BiomeGrid::paste(
        &mut world,
        target,
        &grid,
        &BiomePasteOptions { preview: true },
    )
    .expect("preview");

    assert_eq!(paste.changed, 1);
    assert_eq!(paste.changes[0].pos, target);
    assert_eq!(world.biome_at(target), Some(biome("test:cold")));
    assert_eq!(world.biome_at(target + IVec3::X), Some(biome("test:warm")));
}

#[test]
fn missing_biome_is_a_typed_error_and_changes_nothing() {
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 1, 1));
    for pos in selection.iter() {
        if pos != IVec3::new(1, 0, 1) {
            world.put_biome(pos, "test:present");
        }
    }

    let error = BiomeGrid::capture(&world, &selection).expect_err("missing cell");
    assert_eq!(error, WorldEditError::ChunkNotLoaded((0, 0)));

    // The failed read left every existing cell untouched.
    for pos in selection.iter() {
        if pos == IVec3::new(1, 0, 1) {
            assert_eq!(world.biome_at(pos), None);
        } else {
            assert_eq!(world.biome_at(pos), Some(biome("test:present")));
        }
    }
}

#[test]
fn capture_fallback_fills_only_unavailable_cells() {
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    world.put_biome(IVec3::ZERO, "test:present");

    let fallback = biome("test:fallback");
    let grid =
        BiomeGrid::capture_with_fallback(&world, &selection, Some(&fallback)).expect("capture");
    assert_eq!(grid.get(IVec3::ZERO), Some(&biome("test:present")));
    assert_eq!(grid.get(IVec3::X), Some(&fallback));
}

#[test]
fn rotated_then_flipped_grid_keeps_every_cell() {
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(3, 2, 1));
    seed(&mut world, &selection, "src");
    let grid = BiomeGrid::capture(&world, &selection).expect("capture");

    let turned = grid
        .rotate_y(Rotation::Clockwise90)
        .flipped(BiomeFlip::North)
        .rotate_x(Rotation::Clockwise180)
        .flipped(BiomeFlip::Up);
    assert_eq!(turned.volume(), grid.volume());

    let mut names: Vec<&str> = turned.iter().map(|(_, id)| id.as_str()).collect();
    names.sort_unstable();
    let mut original: Vec<&str> = grid.iter().map(|(_, id)| id.as_str()).collect();
    original.sort_unstable();
    assert_eq!(names, original);
}

#[test]
fn change_list_is_stable_for_a_repeated_paste() {
    let grid = BiomeGrid::filled(IVec3::new(2, 2, 2), "test:one").expect("grid");
    let mut world = MemoryWorld::new(common::WORLD);
    let first = BiomeGrid::paste(
        &mut world,
        IVec3::ZERO,
        &grid,
        &BiomePasteOptions::default(),
    )
    .expect("paste");
    assert_eq!(first.changed, 8);

    let second = BiomeGrid::paste(
        &mut world,
        IVec3::ZERO,
        &grid,
        &BiomePasteOptions::default(),
    )
    .expect("paste");
    assert_eq!(second.changed, 0);
    assert!(second.changes.is_empty());

    let expected_changes: Vec<BiomeChange> = (0..2)
        .flat_map(|y| (0..2).flat_map(move |z| (0..2).map(move |x| IVec3::new(x, y, z))))
        .map(|pos| BiomeChange {
            pos,
            before: None,
            after: biome("test:one"),
        })
        .collect();
    assert_eq!(first.changes, expected_changes);
}
