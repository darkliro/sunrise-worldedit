//! Clipboard v2: entities and biomes travel with the blocks.
//!
//! These tests pin the dense `BiomeGrid` clipboard, entity capture/paste under
//! `-e`, deferred entity/biome job phases, history ordering and the capability
//! gate for hosts without entity or biome support.

mod common;

use glam::{IVec3, Vec3};
use sunrise_core::nbt::Tag;
use sunrise_worldedit::editor::apply_history_entry_mut;
use sunrise_worldedit::model::entity::{entity_kind, entity_uuid};
use sunrise_worldedit::types::{CopyOptions, EntityChange};
use sunrise_worldedit::*;

struct BlocksOnlyWorld {
    inner: MemoryWorld,
}

impl MaskContext for BlocksOnlyWorld {}

impl WorldEditWorld for BlocksOnlyWorld {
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
}

fn service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    (WorldEditService::new(dir.path()), dir)
}

fn exec<W: WorldEditWorld>(
    service: &mut WorldEditService,
    world: &mut W,
    command: &str,
) -> Result<CommandResponse> {
    let mut sink: Vec<String> = Vec::new();
    service.execute("alice", command, &AllowAll, world, &mut sink)
}

fn exec_ok<W: WorldEditWorld>(
    service: &mut WorldEditService,
    world: &mut W,
    command: &str,
) -> CommandResponse {
    exec(service, world, command).unwrap_or_else(|e| panic!("command {command:?} failed: {e}"))
}

fn pos_list(pos: Vec3) -> Tag {
    Tag::List(vec![
        Tag::Double(f64::from(pos.x).to_bits()),
        Tag::Double(f64::from(pos.y).to_bits()),
        Tag::Double(f64::from(pos.z).to_bits()),
    ])
}

fn entity_nbt(kind: &str, pos: Vec3, uuid: [i32; 4], passengers: Vec<Tag>) -> Tag {
    let mut entries: Vec<(&'static str, Tag)> = vec![
        ("id", Tag::String(kind.into())),
        ("Pos", pos_list(pos)),
        ("UUID", Tag::IntArray(uuid.to_vec())),
    ];
    if !passengers.is_empty() {
        entries.push(("Passengers", Tag::List(passengers)));
    }
    Tag::compound(entries)
}

fn entity(kind: &str, pos: Vec3, uuid: [i32; 4], passengers: Vec<Tag>) -> EntitySnapshot {
    EntitySnapshot {
        id: None,
        pos,
        nbt: entity_nbt(kind, pos, uuid, passengers),
    }
}

fn pig(pos: Vec3, uuid: [i32; 4]) -> EntitySnapshot {
    entity("minecraft:pig", pos, uuid, Vec::new())
}

fn floor(pos: Vec3) -> IVec3 {
    IVec3::new(
        pos.x.floor() as i32,
        pos.y.floor() as i32,
        pos.z.floor() as i32,
    )
}

fn entities_in_block(world: &MemoryWorld, block: IVec3) -> Vec<&EntitySnapshot> {
    world.entities().filter(|e| floor(e.pos) == block).collect()
}

fn entity_id_at(world: &MemoryWorld, block: IVec3) -> Option<EntityId> {
    entities_in_block(world, block).first().and_then(|e| e.id)
}

fn uuid_count(nbt: &Nbt) -> usize {
    let mut count = usize::from(nbt.get("UUID").is_some());
    if let Some(Tag::List(passengers)) = nbt.get("Passengers") {
        count += passengers.iter().map(uuid_count).sum::<usize>();
    }
    count
}

fn spawned_ids(entry: &HistoryEntry) -> Vec<EntityId> {
    let mut ids: Vec<EntityId> = entry
        .entities
        .iter()
        .filter_map(|change| match change {
            EntityChange::Spawned { id, .. } => Some(*id),
            EntityChange::Removed { .. } => None,
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn removed_ids(entry: &HistoryEntry) -> Vec<EntityId> {
    let mut ids: Vec<EntityId> = entry
        .entities
        .iter()
        .filter_map(|change| match change {
            EntityChange::Removed { id, .. } => Some(*id),
            EntityChange::Spawned { .. } => None,
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn undo_entry(service: &WorldEditService) -> HistoryEntry {
    service
        .sessions
        .histories
        .get("alice")
        .and_then(|history| history.undo.last())
        .cloned()
        .expect("undo entry")
}

fn redo_entry(service: &WorldEditService) -> HistoryEntry {
    service
        .sessions
        .histories
        .get("alice")
        .and_then(|history| history.redo.last())
        .cloned()
        .expect("redo entry")
}

#[test]
fn copy_and_paste_move_entities_with_fresh_ids_through_undo_and_redo() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");

    // A pig and a horse carrying a nested pig rider, plus the rider as its own
    // world entity: capture must keep the vehicle and drop the nested rider
    // from the flat entry list.
    let rider = entity(
        "minecraft:pig",
        Vec3::new(1.5, 0.0, 0.5),
        [3, 0, 0, 0],
        Vec::new(),
    );
    let source_pig = world.put_entity(pig(Vec3::new(0.5, 0.0, 0.5), [1, 0, 0, 0]));
    world.put_entity(entity(
        "minecraft:horse",
        Vec3::new(1.1, 0.0, 0.1),
        [2, 0, 0, 0],
        vec![rider.nbt.clone()],
    ));
    world.put_entity(rider);

    service.set_selection("alice", selection);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//copy -e").messages,
        vec!["Copied 2 blocks"]
    );
    let clipboard = service
        .sessions
        .clipboard("alice")
        .cloned()
        .expect("clipboard");
    assert_eq!(
        clipboard.entities.len(),
        2,
        "vehicle kept, nested rider dropped"
    );
    let relative = |kind: &str| {
        clipboard
            .entities
            .entries
            .iter()
            .find(|entry| entity_kind(&entry.snapshot.nbt).as_deref() == Some(kind))
            .map(|entry| entry.relative)
            .expect("entry")
    };
    // Offsets are anchored at the copy placement (the selection minimum here).
    assert_eq!(relative("minecraft:pig"), IVec3::ZERO);
    assert_eq!(relative("minecraft:horse"), IVec3::new(1, 0, 0));

    service
        .positions
        .insert("alice".to_owned(), IVec3::new(10, 0, 0));
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(10, 0, 0), IVec3::new(11, 0, 0)),
    );
    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -e").messages,
        vec!["2 blocks changed"]
    );

    assert_eq!(
        world
            .block_state(IVec3::new(10, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
    assert_eq!(
        world
            .block_state(IVec3::new(11, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt")
    );

    let pasted_pig = entity_id_at(&world, IVec3::new(10, 0, 0)).expect("pasted pig");
    let pasted_horse = entity_id_at(&world, IVec3::new(11, 0, 0)).expect("pasted horse");
    let pasted_entities = entities_in_block(&world, IVec3::new(10, 0, 0));
    assert_eq!(
        entity_kind(&pasted_entities[0].nbt).as_deref(),
        Some("minecraft:pig")
    );

    let horses = entities_in_block(&world, IVec3::new(11, 0, 0));
    assert_eq!(
        entity_kind(&horses[0].nbt).as_deref(),
        Some("minecraft:horse")
    );
    assert_eq!(
        uuid_count(&horses[0].nbt),
        0,
        "root and rider UUIDs stripped"
    );
    match horses[0].nbt.get("Passengers") {
        Some(Tag::List(passengers)) => assert_eq!(passengers.len(), 1, "rider preserved"),
        other => panic!("expected the rider to stay nested, got {other:?}"),
    }
    assert_eq!(uuid_count(&pasted_entities[0].nbt), 0, "UUID stripped");

    let entry = undo_entry(&service);
    assert_eq!(spawned_ids(&entry), {
        let mut ids = vec![pasted_pig, pasted_horse];
        ids.sort_unstable();
        ids
    });

    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo").messages,
        vec!["Undid 2 blocks"]
    );
    assert!(entities_in_block(&world, IVec3::new(10, 0, 0)).is_empty());
    assert!(entities_in_block(&world, IVec3::new(11, 0, 0)).is_empty());
    assert_eq!(
        entity_id_at(&world, IVec3::ZERO),
        Some(source_pig),
        "source pig survives undo"
    );
    assert!(
        world
            .block_state(IVec3::new(10, 0, 0))
            .is_some_and(|state| common::is_air(&state))
    );

    let redo = redo_entry(&service);
    assert_eq!(spawned_ids(&redo), spawned_ids(&entry));

    assert_eq!(
        exec_ok(&mut service, &mut world, "//redo").messages,
        vec!["Redid 2 blocks"]
    );
    let repasted_pig = entity_id_at(&world, IVec3::new(10, 0, 0)).expect("repasted pig");
    let repasted_horse = entity_id_at(&world, IVec3::new(11, 0, 0)).expect("repasted horse");
    assert_ne!(repasted_pig, pasted_pig, "redo spawns a fresh entity id");
    assert_ne!(repasted_horse, pasted_horse);

    let entry = undo_entry(&service);
    assert_eq!(spawned_ids(&entry), {
        let mut ids = vec![repasted_pig, repasted_horse];
        ids.sort_unstable();
        ids
    });

    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo").messages,
        vec!["Undid 2 blocks"]
    );
    assert!(entities_in_block(&world, IVec3::new(10, 0, 0)).is_empty());
    assert!(entities_in_block(&world, IVec3::new(11, 0, 0)).is_empty());
}

#[test]
fn cut_removes_source_entities_and_undo_restores_blocks_before_spawning() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put(IVec3::new(1, 0, 0), "minecraft:dirt");
    let source_id = world.put_entity(pig(Vec3::new(0.5, 0.0, 0.5), [7, 0, 0, 0]));

    service.set_selection("alice", selection);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//cut -e").messages,
        vec!["2 blocks changed", "Cut 2 blocks"]
    );
    assert_eq!(
        service
            .sessions
            .clipboard("alice")
            .expect("clipboard")
            .entities
            .len(),
        1
    );
    assert!(world.entities().next().is_none(), "source entity removed");
    assert!(
        world
            .block_state(IVec3::ZERO)
            .is_some_and(|state| common::is_air(&state))
    );

    let entry = undo_entry(&service);
    assert_eq!(removed_ids(&entry), vec![source_id]);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo").messages,
        vec!["Undid 2 blocks"]
    );
    assert_eq!(
        world
            .block_state(IVec3::ZERO)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone"),
        "blocks are restored before the entity is spawned"
    );
    let restored = entity_id_at(&world, IVec3::ZERO).expect("restored entity");
    assert_eq!(
        uuid_count(&entities_in_block(&world, IVec3::ZERO)[0].nbt),
        1,
        "cut keeps the entity identity"
    );
    let redo = redo_entry(&service);
    assert_eq!(
        removed_ids(&redo),
        vec![restored],
        "redo removes the new id"
    );

    assert_eq!(
        exec_ok(&mut service, &mut world, "//redo").messages,
        vec!["Redid 2 blocks"]
    );
    assert!(world.entities().next().is_none());
    assert!(
        world
            .block_state(IVec3::ZERO)
            .is_some_and(|state| common::is_air(&state))
    );
}

#[test]
fn copy_and_paste_biomes_round_trip_through_undo_and_redo() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 0, 0));
    common::fill_air(&mut world, &selection);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put_biome(IVec3::ZERO, "minecraft:plains");
    world.put_biome(IVec3::new(1, 0, 0), "minecraft:desert");

    service.set_selection("alice", selection);
    assert_eq!(
        exec_ok(&mut service, &mut world, "//copy -b").messages,
        vec!["Copied 2 blocks"]
    );
    assert!(
        service
            .sessions
            .clipboard("alice")
            .expect("clipboard")
            .biomes
            .is_some(),
        "//copy -b stores a dense lattice"
    );

    let destination = IVec3::new(5, 0, 0);
    service.positions.insert("alice".to_owned(), destination);
    common::fill_air(
        &mut world,
        &common::selection(destination, destination + IVec3::new(1, 0, 0)),
    );
    world.put_biome(destination, "minecraft:ocean");
    world.put_biome(destination + IVec3::new(1, 0, 0), "minecraft:ocean");

    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste -b").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(
        world.biome_at(destination).as_ref().map(BiomeId::as_str),
        Some("minecraft:plains")
    );
    assert_eq!(
        world
            .biome_at(destination + IVec3::new(1, 0, 0))
            .as_ref()
            .map(BiomeId::as_str),
        Some("minecraft:desert")
    );
    assert_eq!(undo_entry(&service).biomes.len(), 2);

    assert_eq!(
        exec_ok(&mut service, &mut world, "//undo").messages,
        vec!["Undid 1 blocks"]
    );
    assert_eq!(
        world.biome_at(destination).as_ref().map(BiomeId::as_str),
        Some("minecraft:ocean")
    );
    assert_eq!(
        world
            .biome_at(destination + IVec3::new(1, 0, 0))
            .as_ref()
            .map(BiomeId::as_str),
        Some("minecraft:ocean")
    );

    assert_eq!(
        exec_ok(&mut service, &mut world, "//redo").messages,
        vec!["Redid 1 blocks"]
    );
    assert_eq!(
        world.biome_at(destination).as_ref().map(BiomeId::as_str),
        Some("minecraft:plains")
    );
    assert_eq!(
        world
            .biome_at(destination + IVec3::new(1, 0, 0))
            .as_ref()
            .map(BiomeId::as_str),
        Some("minecraft:desert")
    );
}

// ---------------------------------------------------------------------------
// Transform alignment: one 2x2x2 cube where every cell has a unique block, a
// unique biome and an entity with a known UUID. After any transform, the block
// cell, the biome cell and the entity offset for the same source cell must
// still line up, and a paste must put all three at the same world position.
// ---------------------------------------------------------------------------

const CUBE_STATES: [&str; 8] = [
    "minecraft:stone",
    "minecraft:dirt",
    "minecraft:sand",
    "minecraft:gravel",
    "minecraft:oak_planks",
    "minecraft:cobblestone",
    "minecraft:glass",
    "minecraft:sandstone",
];

fn cube_cells() -> Vec<(IVec3, &'static str, String, [i32; 4])> {
    let base = IVec3::new(2, 5, 3);
    (0..8)
        .map(|index| {
            let offset = IVec3::new(index % 2, (index / 4) % 2, (index / 2) % 2);
            (
                base + offset,
                CUBE_STATES[index as usize],
                format!("test:biome{index}"),
                [index + 1, 0, 0, 0],
            )
        })
        .collect()
}

fn build_world_and_clipboard() -> (EditEngine, MemoryWorld, Clipboard) {
    let engine = EditEngine::new(128);
    let mut world = MemoryWorld::new(common::WORLD);
    let base = IVec3::new(2, 5, 3);
    let selection = common::selection(base, base + IVec3::new(1, 1, 1));
    for (cell, state, biome, uuid) in cube_cells() {
        world.put(cell, "minecraft:air");
        world.put(cell, state);
        world.put_biome(cell, biome);
        world.put_entity(pig(cell.as_vec3() + Vec3::new(0.5, 0.0, 0.5), uuid));
    }
    let placement = IVec3::new(1, 4, 2);
    let clipboard = engine
        .copy_with_options(
            &mut world,
            &selection,
            placement,
            CopyOptions {
                entities: true,
                biomes: true,
            },
        )
        .expect("copy with entities and biomes");
    (engine, world, clipboard)
}

fn local_of_state(clipboard: &Clipboard, state: &str) -> IVec3 {
    for index in 0..clipboard.block.blocks.len() {
        let pos = clipboard.block.position_of(index).expect("position");
        if clipboard.block.state_at(pos) == Some(state) {
            return pos;
        }
    }
    panic!("no {state} in clipboard");
}

fn local_of_biome(clipboard: &Clipboard, biome: &str) -> IVec3 {
    clipboard
        .biomes
        .as_ref()
        .expect("biomes")
        .iter()
        .find(|(_, cell)| cell.as_str() == biome)
        .map(|(local, _)| local)
        .expect("biome cell")
}

fn relative_of_uuid(clipboard: &Clipboard, uuid: [i32; 4]) -> IVec3 {
    clipboard
        .entities
        .entries
        .iter()
        .find(|entry| entity_uuid(&entry.snapshot.nbt) == Some(uuid))
        .map(|entry| entry.relative)
        .expect("entity entry")
}

fn assert_labelled_alignment(clipboard: &Clipboard) {
    let base = clipboard.source_min - clipboard.origin;
    for (_, state, biome, uuid) in cube_cells() {
        let block_local = local_of_state(clipboard, state);
        assert_eq!(
            local_of_biome(clipboard, &biome),
            block_local,
            "biome {biome} detached from {state}"
        );
        assert_eq!(
            relative_of_uuid(clipboard, uuid),
            base + block_local,
            "entity {uuid:?} detached from {state}"
        );
    }
}

fn assert_paste_alignment(
    engine: &EditEngine,
    world: &mut MemoryWorld,
    clipboard: &Clipboard,
    destination: IVec3,
) {
    let base = clipboard.source_min - clipboard.origin;
    for (_, _, _, uuid) in cube_cells() {
        let target = destination + relative_of_uuid(clipboard, uuid);
        world.put(target, "minecraft:air");
        world.put_biome(target, "minecraft:ocean");
    }

    let options = PasteOptions {
        entities: true,
        biomes: true,
        ..PasteOptions::default()
    };
    let mut job = engine
        .paste(world, clipboard, destination, options, "paste")
        .expect("paste");
    engine.run(world, &mut job).expect("run paste");

    for (_, state, biome, _) in cube_cells() {
        let target = destination + base + local_of_state(clipboard, state);
        assert_eq!(
            world.block_state(target).as_deref().map(common::state_name),
            Some(state),
            "block {state} landed at {target}"
        );
        assert_eq!(
            world.biome_at(target).as_ref().map(BiomeId::as_str),
            Some(biome.as_str()),
            "biome {biome} landed at {target}"
        );
        let entities = entities_in_block(world, target);
        assert_eq!(entities.len(), 1, "one pasted entity at {target}");
        assert_eq!(
            entity_kind(&entities[0].nbt).as_deref(),
            Some("minecraft:pig")
        );
        assert_eq!(uuid_count(&entities[0].nbt), 0);
    }
}

#[test]
fn rotate_90_keeps_blocks_entities_and_biomes_on_the_same_pivot() {
    let (engine, mut world, mut clipboard) = build_world_and_clipboard();
    assert_labelled_alignment(&clipboard);

    engine
        .rotate_clipboard(&mut clipboard, Rotation::Clockwise90)
        .expect("rotate");
    assert_eq!(clipboard.block.size, IVec3::new(2, 2, 2));
    assert_labelled_alignment(&clipboard);
    assert_paste_alignment(&engine, &mut world, &clipboard, IVec3::new(30, 10, 30));
}

#[test]
fn flip_north_east_and_up_keep_blocks_entities_and_biomes_aligned() {
    for (step, axis) in [FlipAxis::NorthSouth, FlipAxis::EastWest, FlipAxis::UpDown]
        .into_iter()
        .enumerate()
    {
        let (engine, mut world, mut clipboard) = build_world_and_clipboard();
        engine
            .flip_clipboard(&mut clipboard, axis)
            .expect("flip clipboard");
        assert_eq!(clipboard.block.size, IVec3::new(2, 2, 2));
        assert_labelled_alignment(&clipboard);
        let destination = IVec3::new(30 + 10 * step as i32, 10, 30);
        assert_paste_alignment(&engine, &mut world, &clipboard, destination);
    }
}

#[test]
fn paste_without_flags_ignores_stored_entities_and_biomes() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    world.put(IVec3::ZERO, "minecraft:stone");
    world.put_biome(IVec3::ZERO, "minecraft:plains");
    world.put_entity(pig(Vec3::new(0.5, 0.0, 0.5), [1, 0, 0, 0]));

    service.set_selection("alice", selection);
    exec_ok(&mut service, &mut world, "//copy -e -b");

    let destination = IVec3::new(5, 0, 0);
    service.positions.insert("alice".to_owned(), destination);
    world.put(destination, "minecraft:air");
    world.put_biome(destination, "minecraft:ocean");

    assert_eq!(
        exec_ok(&mut service, &mut world, "//paste").messages,
        vec!["1 blocks changed"]
    );
    assert_eq!(world.entities().count(), 1, "no entity was spawned");
    assert_eq!(
        world.biome_at(destination).as_ref().map(BiomeId::as_str),
        Some("minecraft:ocean"),
        "the destination biome is untouched"
    );
    assert_eq!(
        world
            .block_state(destination)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn capability_gate_refuses_entity_and_biome_flags_on_block_only_hosts() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    common::fill_air(&mut world, &selection);
    world.put_biome(IVec3::ZERO, "minecraft:plains");
    service.set_selection("alice", selection);
    exec_ok(&mut service, &mut world, "//copy -e -b");

    let mut blocks_only = BlocksOnlyWorld {
        inner: MemoryWorld::new(common::WORLD),
    };
    for command in ["//copy -e", "//copy -b", "//paste -e", "//paste -b"] {
        match exec(&mut service, &mut blocks_only, command) {
            Err(WorldEditError::CapabilityUnavailable(capability)) => {
                assert!(
                    capability == "entities" || capability == "biomes",
                    "{command} reported {capability:?}"
                );
            }
            other => panic!("{command} must be refused, got {other:?}"),
        }
    }
}

#[test]
fn entity_only_paste_job_replays_through_history() {
    let engine = EditEngine::new(64);
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    world.put(IVec3::ZERO, "minecraft:air");
    world.put_entity(pig(Vec3::new(0.5, 0.0, 0.5), [9, 0, 0, 0]));

    let clipboard = engine
        .copy_with_options(
            &mut world,
            &selection,
            IVec3::ZERO,
            CopyOptions {
                entities: true,
                biomes: false,
            },
        )
        .expect("copy entities");

    let destination = IVec3::new(5, 0, 0);
    world.put(destination, "minecraft:air");
    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            destination,
            PasteOptions {
                entities: true,
                ..PasteOptions::default()
            },
            "paste entities",
        )
        .expect("paste entities");
    assert!(job.history.changes.is_empty(), "no block is written");
    assert_eq!(job.post_entity_spawns.len(), 1);
    engine.run(&mut world, &mut job).expect("run entity paste");
    assert_eq!(job.history.len(), 1);
    let EntityChange::Spawned { id: spawned, .. } = &job.history.entities[0] else {
        panic!("expected a spawned entity change");
    };
    let spawned = *spawned;
    assert_eq!(entity_id_at(&world, destination), Some(spawned));

    let mut entry = job.history.clone();
    assert_eq!(
        apply_history_entry_mut(&mut world, &mut entry, HistoryDirection::Undo, 64).expect("undo"),
        0
    );
    assert!(entities_in_block(&world, destination).is_empty());

    assert_eq!(
        apply_history_entry_mut(&mut world, &mut entry, HistoryDirection::Redo, 64).expect("redo"),
        0
    );
    let EntityChange::Spawned { id: respawned, .. } = &entry.entities[0] else {
        panic!("expected a spawned entity change");
    };
    assert_ne!(*respawned, spawned);
    assert_eq!(entity_id_at(&world, destination), Some(*respawned));
}

#[test]
fn biome_only_paste_job_replays_through_history() {
    let engine = EditEngine::new(64);
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::ZERO);
    world.put(IVec3::ZERO, "minecraft:air");
    world.put_biome(IVec3::ZERO, "minecraft:plains");

    let clipboard = engine
        .copy_with_options(
            &mut world,
            &selection,
            IVec3::ZERO,
            CopyOptions {
                entities: false,
                biomes: true,
            },
        )
        .expect("copy biomes");

    let destination = IVec3::new(7, 0, 0);
    world.put(destination, "minecraft:air");
    world.put_biome(destination, "minecraft:ocean");
    let mut job = engine
        .paste(
            &mut world,
            &clipboard,
            destination,
            PasteOptions {
                biomes: true,
                ..PasteOptions::default()
            },
            "paste biomes",
        )
        .expect("paste biomes");
    assert!(job.history.changes.is_empty(), "no block is written");
    assert!(job.post_biomes.is_some());
    engine.run(&mut world, &mut job).expect("run biome paste");
    assert_eq!(job.history.biomes.len(), 1);
    assert_eq!(
        world.biome_at(destination).as_ref().map(BiomeId::as_str),
        Some("minecraft:plains")
    );

    let mut entry = job.history.clone();
    apply_history_entry_mut(&mut world, &mut entry, HistoryDirection::Undo, 64).expect("undo");
    assert_eq!(
        world.biome_at(destination).as_ref().map(BiomeId::as_str),
        Some("minecraft:ocean")
    );

    apply_history_entry_mut(&mut world, &mut entry, HistoryDirection::Redo, 64).expect("redo");
    assert_eq!(
        world.biome_at(destination).as_ref().map(BiomeId::as_str),
        Some("minecraft:plains")
    );
}
