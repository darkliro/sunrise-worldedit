//! Clipboard anchoring, paste options and origin-relative transforms.
//!
//! These pin the new copy/paste contract: `origin` is the placement anchor,
//! `source_min` is the world minimum of the copied region, and transforms are
//! applied around the clipboard origin so pasting keeps the same relative
//! offset.

mod common;

use glam::IVec3;
use sunrise_worldedit::*;

fn engine() -> EditEngine {
    EditEngine::default()
}

#[test]
fn copy_with_origin_records_placement_and_source_min() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");

    let clipboard = engine
        .copy_with_origin(&mut world, &selection, IVec3::new(5, 64, 5))
        .expect("copy");

    assert_eq!(
        clipboard.origin,
        IVec3::new(5, 64, 5),
        "the origin must be the placement position"
    );
    assert_eq!(
        clipboard.source_min,
        selection.min(),
        "source_min must be the selection minimum"
    );
    assert_eq!(clipboard.world_id, common::WORLD);
    assert_eq!(clipboard.selection, Some(selection));
    assert_eq!(clipboard.block.size, IVec3::new(2, 1, 2));
}

#[test]
fn paste_keeps_the_copy_time_relative_offset() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 11), "minecraft:dirt");

    let clipboard = engine
        .copy_with_origin(&mut world, &selection, IVec3::new(5, 64, 5))
        .expect("copy");

    // Copy-time layout: source_min - origin = (5, 0, 5). Pasting at
    // (20, 64, 20) shifts that layout to (25, 64, 25).
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(25, 64, 25), IVec3::new(26, 64, 26)),
    );
    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            IVec3::new(20, 64, 20),
            PasteOptions::default(),
            "paste",
        )
        .expect("paste");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(
        world
            .block_state(IVec3::new(25, 64, 25))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone"),
        "relative cell (0,0,0) lands at source_min-offset from the destination"
    );
    assert_eq!(
        world
            .block_state(IVec3::new(26, 64, 26))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt"),
        "relative cell (1,0,1) keeps its offset too"
    );
}

#[test]
fn paste_at_origin_uses_the_original_world_coordinates() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(10, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");

    let clipboard = engine
        .copy_with_origin(&mut world, &selection, IVec3::new(5, 64, 5))
        .expect("copy");
    // Clear the source so a paste is observable.
    world.put(IVec3::new(10, 64, 10), "minecraft:air");
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(99, 64, 99), IVec3::new(99, 64, 99)),
    );

    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            IVec3::new(99, 64, 99),
            PasteOptions {
                at_origin: true,
                ..PasteOptions::default()
            },
            "paste -o",
        )
        .expect("paste -o");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(
        world
            .block_state(IVec3::new(10, 64, 10))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone"),
        "at_origin pastes back at the original coordinates"
    );
    assert!(
        !common::is_filled(&world, IVec3::new(99, 64, 99)),
        "at_origin ignores the supplied destination"
    );
}

#[test]
fn paste_preview_writes_nothing_and_returns_bounds() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 10));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 10), "minecraft:dirt");

    let clipboard = engine
        .copy_with_origin(&mut world, &selection, IVec3::new(5, 64, 5))
        .expect("copy");

    let destination = IVec3::new(30, 64, 30);
    common::fill_air(
        &mut world,
        &common::selection(destination, destination + IVec3::new(1, 0, 0)),
    );
    let (mut job, preview) = engine
        .paste_with_selection(
            &mut world,
            &clipboard,
            destination,
            PasteOptions {
                preview: true,
                ..PasteOptions::default()
            },
            "paste -n",
        )
        .expect("preview");

    assert!(job.history.is_empty(), "a preview records no changes");
    common::run_job(&engine, &mut world, &mut job);
    assert!(
        !common::is_filled(&world, destination),
        "a preview must not write blocks"
    );

    // destination - origin + source_min = (35, 64, 35).
    let preview = preview.expect("preview returns a selection");
    assert_eq!(preview.min(), IVec3::new(35, 64, 35));
    assert_eq!(preview.max(), IVec3::new(36, 64, 35));
}

#[test]
fn paste_select_after_updates_the_selection_bounds() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(10, 64, 10), IVec3::new(11, 64, 11));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(10, 64, 10), "minecraft:stone");
    world.put(IVec3::new(11, 64, 11), "minecraft:dirt");

    let clipboard = engine
        .copy_with_origin(&mut world, &selection, IVec3::new(5, 64, 5))
        .expect("copy");

    let destination = IVec3::new(40, 64, 40);
    // destination - origin + source_min = (45, 64, 45).
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(45, 64, 45), IVec3::new(46, 64, 46)),
    );
    let (mut job, pasted) = engine
        .paste_with_selection(
            &mut world,
            &clipboard,
            destination,
            PasteOptions {
                select_after: true,
                ..PasteOptions::default()
            },
            "paste -s",
        )
        .expect("paste -s");
    common::run_job(&engine, &mut world, &mut job);

    // destination - origin + source_min = (45, 64, 45).
    let pasted = pasted.expect("select_after returns the pasted bounds");
    assert_eq!(pasted.min(), IVec3::new(45, 64, 45));
    assert_eq!(pasted.max(), IVec3::new(46, 64, 46));
}

#[test]
fn paste_source_mask_filters_the_copied_states() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(0, 0, 0), IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");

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
                source_mask: Some(common::mask("stone")),
                ..PasteOptions::default()
            },
            "paste -m stone",
        )
        .expect("paste -m");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(
        world
            .block_state(destination)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert!(
        !common::is_filled(&world, destination + IVec3::new(1, 0, 0)),
        "the dirt cell is filtered out by the source mask"
    );
}

#[test]
fn paste_ignore_air_leaves_the_target_untouched() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(0, 0, 0), IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::new(0, 0, 0), "minecraft:stone");

    let clipboard = engine.copy(&mut world, &selection).expect("copy");
    let destination = IVec3::new(20, 0, 0);
    world.put(destination, "minecraft:gold_block");
    world.put(destination + IVec3::new(1, 0, 0), "minecraft:gold_block");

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
        .expect("paste -a");
    common::run_job(&engine, &mut world, &mut job);

    assert_eq!(
        world
            .block_state(destination)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert_eq!(
        world
            .block_state(destination + IVec3::new(1, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:gold_block"),
        "ignore_air must not overwrite with clipboard air"
    );
}

#[test]
fn paste_skip_structure_void_is_opt_in() {
    let engine = engine();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::new(0, 0, 0), IVec3::new(0, 0, 0));
    world.put(IVec3::new(0, 0, 0), "minecraft:structure_void");

    let clipboard = engine.copy(&mut world, &selection).expect("copy");

    let included = IVec3::new(20, 0, 0);
    common::fill_air(&mut world, &common::selection(included, included));
    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            included,
            PasteOptions {
                skip_structure_void: false,
                ..PasteOptions::default()
            },
            "paste",
        )
        .expect("paste");
    common::run_job(&engine, &mut world, &mut job);
    assert_eq!(
        world
            .block_state(included)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:structure_void"),
        "skip_structure_void = false must write structure void"
    );

    let skipped = IVec3::new(30, 0, 0);
    common::fill_air(&mut world, &common::selection(skipped, skipped));
    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            skipped,
            PasteOptions {
                skip_structure_void: true,
                ..PasteOptions::default()
            },
            "paste -v",
        )
        .expect("paste -v");
    common::run_job(&engine, &mut world, &mut job);
    assert!(
        !common::is_filled(&world, skipped),
        "skip_structure_void = true must leave the target air"
    );
}

#[test]
fn rotate_clipboard3_y90_moves_the_pivot_and_the_cells() {
    let engine = engine();
    let mut block = ModularBlock::new("rot", IVec3::new(2, 1, 1));
    block.set_state(IVec3::ZERO, "minecraft:stone").unwrap();
    block
        .set_state(IVec3::new(1, 0, 0), "minecraft:dirt")
        .unwrap();
    let mut clipboard =
        Clipboard::with_source_min(block, IVec3::ZERO, IVec3::new(10, 0, 0), common::WORLD);

    engine
        .rotate_clipboard3(&mut clipboard, Rotation3::y(Rotation::Clockwise90))
        .expect("rotate");

    // (10, 0, 0) -> (0, 0, 10) about the origin.
    assert_eq!(clipboard.source_min, IVec3::new(0, 0, 10));
    assert_eq!(clipboard.transform, StateTransform::default());
    assert_eq!(clipboard.block.size, IVec3::new(1, 1, 2));
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::ZERO)
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(0, 0, 1))
            .map(common::state_name),
        Some("minecraft:dirt"),
        "the x cells move to z under a Y quarter turn"
    );
}

#[test]
fn rotate_clipboard3_x90_moves_cells_vertically() {
    let engine = engine();
    let mut block = ModularBlock::new("rotx", IVec3::new(1, 2, 1));
    block.set_state(IVec3::ZERO, "minecraft:stone").unwrap();
    block
        .set_state(IVec3::new(0, 1, 0), "minecraft:dirt")
        .unwrap();
    let mut clipboard =
        Clipboard::with_source_min(block, IVec3::ZERO, IVec3::new(10, 0, 0), common::WORLD);

    engine
        .rotate_clipboard3(
            &mut clipboard,
            Rotation3::new(Rotation::None, Rotation::Clockwise90, Rotation::None),
        )
        .expect("rotate X90");

    assert_eq!(
        clipboard.source_min,
        IVec3::new(10, 0, 0),
        "an X rotation leaves an on-axis pivot alone"
    );
    assert_eq!(clipboard.block.size, IVec3::new(1, 1, 2));
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(0, 0, 1))
            .map(common::state_name),
        Some("minecraft:dirt"),
        "the upper cell moves along +z under X90"
    );
}

#[test]
fn rotate_clipboard3_180_moves_the_pivot_and_mirrors_cells() {
    let engine = engine();
    let mut block = ModularBlock::new("rot180", IVec3::new(2, 1, 2));
    block.set_state(IVec3::ZERO, "minecraft:stone").unwrap();
    block
        .set_state(IVec3::new(1, 0, 1), "minecraft:dirt")
        .unwrap();
    let mut clipboard =
        Clipboard::with_source_min(block, IVec3::ZERO, IVec3::new(10, 0, 0), common::WORLD);

    engine
        .rotate_clipboard3(&mut clipboard, Rotation3::y(Rotation::Clockwise180))
        .expect("rotate 180");

    assert_eq!(
        clipboard.source_min,
        IVec3::new(-11, 0, -1),
        "source_min becomes the transformed minimum of the whole structure"
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(1, 0, 1))
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::ZERO)
            .map(common::state_name),
        Some("minecraft:dirt"),
        "a half turn swaps opposite corners"
    );
}

#[test]
fn flip_clipboard_updown_mirrors_y_and_updates_the_pivot() {
    let engine = engine();
    let mut block = ModularBlock::new("flip", IVec3::new(1, 2, 1));
    block.set_state(IVec3::ZERO, "minecraft:stone").unwrap();
    block
        .set_state(IVec3::new(0, 1, 0), "minecraft:dirt")
        .unwrap();
    let mut clipboard =
        Clipboard::with_source_min(block, IVec3::ZERO, IVec3::new(10, 2, 0), common::WORLD);

    engine
        .flip_clipboard(&mut clipboard, FlipAxis::UpDown)
        .expect("flip up");

    assert_eq!(
        clipboard.source_min,
        IVec3::new(10, -3, 0),
        "UpDown mirrors the pivot's y and the structure's new minimum"
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::ZERO)
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    assert_eq!(
        clipboard
            .block
            .state_at(IVec3::new(0, 1, 0))
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn rotation_keeps_block_entities_and_updates_their_coordinates() {
    let engine = engine();
    let mut block = ModularBlock::new("chest", IVec3::new(2, 1, 1));
    block.set_state(IVec3::ZERO, "minecraft:stone").unwrap();
    block
        .set_state(IVec3::new(1, 0, 0), "minecraft:chest")
        .unwrap();
    block.set_block_entity(
        IVec3::new(1, 0, 0),
        common::chest_nbt(IVec3::new(1, 0, 0), "loot"),
    );
    let mut clipboard = Clipboard::with_source_min(block, IVec3::ZERO, IVec3::ZERO, common::WORLD);

    engine
        .rotate_clipboard3(&mut clipboard, Rotation3::y(Rotation::Clockwise90))
        .expect("rotate");

    assert_eq!(clipboard.block.block_entities.len(), 1);
    let (pos, nbt) = &clipboard.block.block_entities[0];
    assert_eq!(
        *pos,
        IVec3::new(0, 0, 1),
        "the block entity moves with its block"
    );
    assert_eq!(
        clipboard.block.state_at(*pos).map(common::state_name),
        Some("minecraft:chest")
    );
    assert_eq!(
        common::nbt_get_str(nbt, "id").as_deref(),
        Some("minecraft:chest")
    );
    assert_eq!(common::nbt_get_int(nbt, "x"), Some(0));
    assert_eq!(common::nbt_get_int(nbt, "y"), Some(0));
    assert_eq!(common::nbt_get_int(nbt, "z"), Some(1));
}
