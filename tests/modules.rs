//! On-disk modules, the module library cache, direct injection and the studio.

mod common;

use std::fs;

use glam::IVec3;
use sunrise_worldedit::*;

fn sample_module() -> ModularBlock {
    let mut module = ModularBlock::new("sample", IVec3::new(2, 2, 2));
    module
        .set_state(IVec3::new(0, 0, 0), "minecraft:stone")
        .unwrap();
    module
        .set_state(
            IVec3::new(1, 0, 0),
            "minecraft:oak_stairs[facing=north,half=bottom]",
        )
        .unwrap();
    module
        .set_state(IVec3::new(1, 1, 1), "minecraft:chest")
        .unwrap();
    module.set_block_entity(
        IVec3::new(1, 1, 1),
        common::chest_nbt(IVec3::new(1, 1, 1), "loot"),
    );
    module.tags.insert("author".to_owned(), "test".to_owned());
    module
}

#[test]
fn encode_decode_round_trip_keeps_palette_and_nbt() {
    let module = sample_module();
    let bytes = encode_module(&module).expect("encode");
    let decoded = decode_module(&bytes).expect("decode");

    assert_eq!(decoded.name, module.name);
    assert_eq!(decoded.size, module.size);
    assert_eq!(decoded.palette, module.palette);
    assert_eq!(decoded.blocks, module.blocks);
    assert_eq!(decoded.tags, module.tags);
    assert_eq!(decoded.block_entities.len(), 1);
    let (pos, tag) = &decoded.block_entities[0];
    assert_eq!(*pos, IVec3::new(1, 1, 1));
    assert_eq!(
        common::nbt_get_str(tag, "id").as_deref(),
        Some("minecraft:chest")
    );
    assert_eq!(decoded, module);
}

#[test]
fn encoding_is_byte_stable() {
    let module = sample_module();
    let first = encode_module(&module).expect("encode");
    let second = encode_module(&module.clone()).expect("encode");
    assert_eq!(
        first, second,
        "the same module must encode to the same bytes"
    );

    let decoded = decode_module(&first).expect("decode");
    let reencoded = encode_module(&decoded).expect("re-encode");
    assert_eq!(first, reencoded, "decode/encode must be a fixed point");
}

#[test]
fn decode_rejects_garbage_and_truncated_payloads() {
    for bad in [
        &[][..],
        &[0u8][..],
        &[0xde, 0xad, 0xbe, 0xef][..],
        &[0xff; 32][..],
    ] {
        assert!(
            decode_module(bad).is_err(),
            "expected {bad:?} to be rejected"
        );
    }

    let bytes = encode_module(&sample_module()).expect("encode");
    assert!(
        decode_module(&bytes[..bytes.len() / 2]).is_err(),
        "truncated payload"
    );

    let mut flipped = bytes;
    flipped[0] ^= 0xff;
    assert!(
        decode_module(&flipped).is_err(),
        "bad magic must be rejected"
    );
}

#[test]
fn library_save_load_list_and_delete() {
    let dir = tempfile::tempdir().expect("tempdir");
    let library = ModuleLibrary::new(dir.path());
    let module = sample_module();

    let path = library.save(&module).expect("save");
    assert!(path.exists(), "save wrote {}", path.display());
    assert_eq!(path, library.module_path("sample"));

    let loaded = library.load("sample").expect("load");
    assert_eq!(&*loaded, &module);

    let list = library.list().expect("list");
    assert!(list.contains(&"sample".to_owned()), "list was {list:?}");

    assert!(library.delete("sample").expect("delete"));
    assert!(
        !library.load("sample").is_ok(),
        "deleted module loads again"
    );
    assert!(!library.list().expect("list").contains(&"sample".to_owned()));
    assert!(!library.delete("sample").expect("delete again"));
}

#[test]
fn library_reload_picks_up_an_externally_written_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let library = ModuleLibrary::new(dir.path());

    let mut module = sample_module();
    library.save(&module).expect("save v1");
    // Prime the cache.
    assert_eq!(
        library
            .load("sample")
            .expect("load v1")
            .state_at(IVec3::ZERO),
        Some("minecraft:stone")
    );

    // Replace the file behind the library's back.
    module
        .set_state(IVec3::new(0, 0, 0), "minecraft:gold_block")
        .unwrap();
    let path = library.module_path("sample");
    fs::write(&path, encode_module(&module).expect("encode v2")).expect("write v2");

    let reloaded = library.reload_all().expect("reload");
    assert!(reloaded >= 1, "reload_all should see the changed module");
    let loaded = library.load("sample").expect("load v2");
    assert_eq!(
        loaded.state_at(IVec3::ZERO),
        Some("minecraft:gold_block"),
        "the cached copy must be refreshed from disk"
    );
}

#[test]
fn inject_module_into_chunk_places_blocks_silently() {
    let mut module = ModularBlock::new("inject", IVec3::new(2, 1, 2));
    module
        .set_state(IVec3::new(0, 0, 0), "minecraft:stone")
        .unwrap();
    module
        .set_state(IVec3::new(1, 0, 1), "minecraft:chest")
        .unwrap();
    module.set_block_entity(
        IVec3::new(1, 0, 1),
        common::chest_nbt(IVec3::new(1, 0, 1), "loot"),
    );

    let mut world = MemoryWorld::new(common::WORLD);
    let origin = IVec3::new(5, 0, 5);
    let placed = inject_module_into_chunk(&mut world, &module, origin).expect("inject");

    assert!(placed > 0, "injection should report a block count");
    assert_eq!(
        world.block_state(origin).as_deref().map(common::state_name),
        Some("minecraft:stone")
    );
    let chest_pos = origin + IVec3::new(1, 0, 1);
    assert!(
        world.block_nbt(chest_pos).is_some(),
        "block entity injected"
    );
    // `inject_module_into_chunk` is the no-history, no-notification write path.
    assert!(
        world.notified.is_empty(),
        "injection is silent, got {:?}",
        world.notified
    );
}

#[test]
fn paste_module_uses_the_same_cells() {
    let mut module = ModularBlock::new("paste", IVec3::new(1, 1, 1));
    module.set_state(IVec3::ZERO, "minecraft:stone").unwrap();

    let mut world = MemoryWorld::new(common::WORLD);
    let placed = paste_module(&mut world, &module, IVec3::new(8, 8, 8)).expect("paste");
    assert_eq!(placed, 1);
    assert!(
        !world.notified.is_empty(),
        "paste notifies the touched chunk"
    );
    assert_eq!(
        world
            .block_state(IVec3::new(8, 8, 8))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn auto_trim_removes_air_borders_and_shifts_content() {
    let mut module = ModularBlock::new("trim", IVec3::new(3, 3, 3));
    module
        .set_state(IVec3::new(1, 1, 1), "minecraft:stone")
        .unwrap();
    module
        .set_state(IVec3::new(2, 1, 1), "minecraft:dirt")
        .unwrap();
    module.set_block_entity(
        IVec3::new(1, 1, 1),
        common::chest_nbt(IVec3::new(1, 1, 1), "loot"),
    );

    auto_trim(&mut module);

    assert_eq!(
        module.size,
        IVec3::new(2, 1, 1),
        "only the two solid cells remain"
    );
    assert_eq!(
        module.state_at(IVec3::ZERO).map(common::state_name),
        Some("minecraft:stone")
    );
    assert_eq!(
        module.state_at(IVec3::new(1, 0, 0)).map(common::state_name),
        Some("minecraft:dirt")
    );
    assert_eq!(
        module.block_entities.len(),
        1,
        "block entities move with the content"
    );
    assert_eq!(module.block_entities[0].0, IVec3::ZERO);
    assert!(module.block_entity_at(IVec3::ZERO).is_some());
}

#[test]
fn auto_trim_leaves_a_fully_solid_module_alone() {
    let mut module = ModularBlock::new("solid", IVec3::new(2, 2, 2));
    for pos in common::selection(IVec3::ZERO, IVec3::new(1, 1, 1)).iter() {
        module.set_state(pos, "minecraft:stone").unwrap();
    }
    auto_trim(&mut module);
    assert_eq!(module.size, IVec3::new(2, 2, 2));
}

// ---------------------------------------------------------------------------
// Studio
// ---------------------------------------------------------------------------

#[test]
fn studio_platform_is_nine_blocks_at_layer_sixty_four() {
    let blocks = platform_blocks();
    assert_eq!(blocks.len(), 9);
    assert_eq!(STUDIO_PLATFORM_Y, 64);
    assert_eq!(STUDIO_ANCHOR, IVec3::new(0, 65, 0));
    for (pos, state) in &blocks {
        assert_eq!(pos.y, 64);
        assert!(pos.x.abs() <= 1 && pos.z.abs() <= 1);
        assert!(state.contains("glass"), "platform block was {state}");
    }
}

#[test]
fn studio_begin_save_and_exit_round_trip_through_the_library() {
    let dir = tempfile::tempdir().expect("tempdir");
    let library = ModuleLibrary::new(dir.path());
    let studio = Studio::new();
    let module = sample_module();

    assert!(!studio.is_active("bob"));
    let session = studio.begin("bob", module.clone());
    assert_eq!(session.player, "bob");
    assert_eq!(session.module.name, "sample");
    assert!(studio.is_active("bob"));

    let saved = studio.save("bob", &library).expect("save");
    assert_eq!(saved.name, "sample");
    assert!(library.load("sample").is_ok());

    let exited = studio.exit("bob").expect("exit");
    assert_eq!(exited.name, "sample");
    assert!(!studio.is_active("bob"));
}

#[test]
fn studio_new_module_creates_an_air_structure() {
    let studio = Studio::new();
    studio
        .new_module("carol", "empty", IVec3::new(4, 3, 2))
        .expect("new_module");
    let session = studio.session("carol").expect("session");
    assert_eq!(session.module.name, "empty");
    assert_eq!(session.module.size, IVec3::new(4, 3, 2));
    assert!(common::is_air(
        session.module.state_at(IVec3::ZERO).expect("state")
    ));
    assert_eq!(session.module.cell_count(), 24);
}
