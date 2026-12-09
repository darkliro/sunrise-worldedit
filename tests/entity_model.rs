//! Entity clipboard capture, identity hygiene and transforms.

use glam::{IVec3, Vec3};
use sunrise_core::nbt::Tag;
use sunrise_worldedit::model::entity::{
    EntityClipboard, FlipDirection, passenger_uuids, strip_uuids,
};
use sunrise_worldedit::types::EntitySnapshot;
use sunrise_worldedit::{FlipAxis, Rotation, Rotation3, WorldEditError};

fn pos_list(pos: Vec3) -> Tag {
    Tag::List(vec![
        Tag::Double(f64::from(pos.x).to_bits()),
        Tag::Double(f64::from(pos.y).to_bits()),
        Tag::Double(f64::from(pos.z).to_bits()),
    ])
}

fn entity_nbt(kind: &str, pos: Vec3, uuid: [i32; 4]) -> Tag {
    Tag::compound([
        ("id", Tag::String(kind.into())),
        ("Pos", pos_list(pos)),
        ("UUID", Tag::IntArray(uuid.to_vec())),
    ])
}

fn entity(kind: &str, pos: Vec3, uuid: [i32; 4]) -> EntitySnapshot {
    EntitySnapshot {
        id: None,
        pos,
        nbt: entity_nbt(kind, pos, uuid),
    }
}

fn pig_at(pos: Vec3, uuid: [i32; 4]) -> EntitySnapshot {
    entity("minecraft:pig", pos, uuid)
}

fn clipboard_of(offsets: &[IVec3]) -> EntityClipboard {
    let snapshots = offsets
        .iter()
        .enumerate()
        .map(|(index, offset)| {
            pig_at(
                offset.as_vec3() + Vec3::splat(0.5),
                [index as i32 + 1, 0, 0, 0],
            )
        })
        .collect::<Vec<_>>();
    EntityClipboard::capture(snapshots, IVec3::ZERO, None).expect("capture")
}

#[test]
fn relative_conversion_floors_and_handles_negative_coordinates() {
    let origin = IVec3::new(-2, 64, -1);
    let clipboard = EntityClipboard::capture(
        vec![
            pig_at(Vec3::new(10.7, 64.2, 10.9), [1, 0, 0, 0]),
            pig_at(Vec3::new(-1.2, 64.0, -0.3), [2, 0, 0, 0]),
        ],
        origin,
        None,
    )
    .expect("capture");

    assert_eq!(clipboard.len(), 2);
    assert_eq!(clipboard.entries[0].relative, IVec3::new(12, 0, 11));
    assert_eq!(clipboard.entries[1].relative, IVec3::new(0, 0, 0));
    assert_eq!(clipboard.min, IVec3::new(0, 0, 0));
    assert_eq!(clipboard.max, IVec3::new(12, 0, 11));
    assert_eq!(clipboard.size(), IVec3::new(13, 1, 12));
    assert_eq!(clipboard.origin, origin);
    assert!(
        clipboard
            .entries
            .iter()
            .all(|entry| entry.snapshot.id.is_none()),
        "clipboard entries never carry a server id"
    );
}

#[test]
fn uuid_strip_is_recursive_and_preserves_unknown_nbt() {
    let rider = Tag::compound([
        ("id", Tag::String("minecraft:pig".into())),
        ("UUID", Tag::IntArray(vec![9, 9, 9, 9])),
        ("UUIDMost", Tag::Long(1)),
        ("UUIDLeast", Tag::Long(2)),
        ("CustomName", Tag::String("rider".into())),
    ]);
    let mut vehicle = Tag::compound([
        ("id", Tag::String("minecraft:chest_boat".into())),
        ("UUID", Tag::IntArray(vec![1, 2, 3, 4])),
        ("UUIDMost", Tag::Long(3)),
        ("UUIDLeast", Tag::Long(4)),
        ("Passengers", Tag::List(vec![rider])),
        ("my_mod:data", Tag::String("keep me".into())),
    ]);

    assert_eq!(strip_uuids(&mut vehicle), 6);

    assert!(vehicle.get("UUID").is_none());
    assert!(vehicle.get("UUIDMost").is_none());
    assert!(vehicle.get("UUIDLeast").is_none());
    assert_eq!(
        vehicle.get("my_mod:data"),
        Some(&Tag::String("keep me".into()))
    );

    let Some(Tag::List(passengers)) = vehicle.get("Passengers") else {
        panic!("passengers preserved");
    };
    let passenger = &passengers[0];
    assert!(passenger.get("UUID").is_none());
    assert!(passenger.get("UUIDMost").is_none());
    assert!(passenger.get("UUIDLeast").is_none());
    assert_eq!(
        passenger.get("CustomName"),
        Some(&Tag::String("rider".into()))
    );
}

#[test]
fn rider_dedup_keeps_the_nested_passenger_tree() {
    let rider = entity_nbt("minecraft:pig", Vec3::new(1.5, 64.5, 0.5), [9, 9, 9, 9]);
    let vehicle = Tag::compound([
        ("id", Tag::String("minecraft:chest_boat".into())),
        ("Pos", pos_list(Vec3::new(0.5, 64.5, 0.5))),
        ("UUID", Tag::IntArray(vec![1, 2, 3, 4])),
        ("Passengers", Tag::List(vec![rider])),
    ]);
    let vehicle = EntitySnapshot {
        id: None,
        pos: Vec3::new(0.5, 64.5, 0.5),
        nbt: vehicle,
    };

    let clipboard = EntityClipboard::capture(
        vec![vehicle, pig_at(Vec3::new(1.5, 64.5, 0.5), [9, 9, 9, 9])],
        IVec3::ZERO,
        None,
    )
    .expect("capture");

    assert_eq!(
        clipboard.len(),
        1,
        "the rider is stored in the vehicle tree"
    );
    assert_eq!(
        clipboard.entries[0].snapshot.nbt.get("id"),
        Some(&Tag::String("minecraft:chest_boat".into()))
    );
    let Some(Tag::List(passengers)) = clipboard.entries[0].snapshot.nbt.get("Passengers") else {
        panic!("vehicle keeps its passengers");
    };
    assert_eq!(passengers.len(), 1);
    assert_eq!(
        passenger_uuids(&clipboard.entries[0].snapshot.nbt),
        vec![[9, 9, 9, 9]]
    );

    let plan = clipboard
        .plan_paste(IVec3::new(100, 64, 100), None)
        .expect("plan");
    assert_eq!(plan.len(), 1, "paste spawns the vehicle once");
    assert_eq!(plan.skipped, 0);
}

#[test]
fn rotate_and_flip_transform_positions() {
    let mut clipboard = clipboard_of(&[IVec3::new(1, 0, 0), IVec3::new(0, 2, 3)]);

    clipboard.rotate_y(Rotation::Clockwise90);
    assert_eq!(clipboard.entries[0].relative, IVec3::new(0, 0, 1));
    assert_eq!(clipboard.entries[1].relative, IVec3::new(-3, 2, 0));
    assert_eq!(clipboard.min, IVec3::new(-3, 0, 0));
    assert_eq!(clipboard.max, IVec3::new(0, 2, 1));

    clipboard.rotate(Rotation3::y(Rotation::Clockwise270));
    assert_eq!(clipboard.entries[0].relative, IVec3::new(1, 0, 0));
    assert_eq!(clipboard.entries[1].relative, IVec3::new(0, 2, 3));

    clipboard.flip(FlipAxis::NorthSouth);
    assert_eq!(clipboard.entries[0].relative, IVec3::new(-1, 0, 0));
    clipboard.flip(FlipAxis::EastWest);
    assert_eq!(clipboard.entries[0].relative, IVec3::new(-1, 0, 0));
    assert_eq!(clipboard.entries[1].relative, IVec3::new(0, 2, -3));

    clipboard.flip_direction(FlipDirection::Up);
    assert_eq!(clipboard.entries[1].relative, IVec3::new(0, -2, -3));
}

#[test]
fn rotate_transforms_rotation_and_facing_nbt() {
    let mut nbt = entity_nbt("minecraft:armor_stand", Vec3::ZERO, [1, 2, 3, 4]);
    if let Tag::Compound(map) = &mut nbt {
        map.insert(
            "Rotation".into(),
            Tag::List(vec![
                Tag::Float(30.0f32.to_bits()),
                Tag::Float(10.0f32.to_bits()),
            ]),
        );
        map.insert("Facing".into(), Tag::String("north".into()));
        map.insert("CustomName".into(), Tag::String("keep".into()));
    }

    let clipboard = EntityClipboard::capture(
        vec![EntitySnapshot {
            id: None,
            pos: Vec3::ZERO,
            nbt,
        }],
        IVec3::ZERO,
        None,
    )
    .expect("capture");

    let mut rotated = clipboard;
    rotated.rotate_y(Rotation::Clockwise90);
    let nbt = &rotated.entries[0].snapshot.nbt;

    let Some(Tag::List(rotation)) = nbt.get("Rotation") else {
        panic!("rotation list");
    };
    assert_eq!(
        f32::from_bits(match rotation[0] {
            Tag::Float(bits) => bits,
            ref other => panic!("expected float, got {other:?}"),
        }),
        120.0
    );
    assert_eq!(
        f32::from_bits(match rotation[1] {
            Tag::Float(bits) => bits,
            ref other => panic!("expected float, got {other:?}"),
        }),
        10.0
    );
    assert_eq!(nbt.get("Facing"), Some(&Tag::String("east".into())));
    assert_eq!(nbt.get("CustomName"), Some(&Tag::String("keep".into())));
}

#[test]
fn flip_transforms_item_frame_facing_byte() {
    let mut nbt = entity_nbt("minecraft:item_frame", Vec3::ZERO, [1, 2, 3, 4]);
    if let Tag::Compound(map) = &mut nbt {
        map.insert("Facing".into(), Tag::Byte(5)); // east
    }

    let mut clipboard = EntityClipboard::capture(
        vec![EntitySnapshot {
            id: None,
            pos: Vec3::ZERO,
            nbt,
        }],
        IVec3::ZERO,
        None,
    )
    .expect("capture");

    clipboard.flip(FlipAxis::NorthSouth);
    assert_eq!(
        clipboard.entries[0].snapshot.nbt.get("Facing"),
        Some(&Tag::Byte(4)), // west
    );
}

#[test]
fn max_entity_count_is_enforced() {
    let snapshots = vec![
        pig_at(Vec3::ZERO, [1, 0, 0, 0]),
        pig_at(Vec3::new(1.0, 0.0, 0.0), [2, 0, 0, 0]),
    ];
    let error =
        EntityClipboard::capture(snapshots, IVec3::ZERO, Some(1)).expect_err("limit must fail");
    assert_eq!(
        error,
        WorldEditError::LimitExceeded {
            volume: 2,
            limit: 1,
        }
    );

    let clipboard = clipboard_of(&[IVec3::ZERO, IVec3::new(1, 0, 0)]);
    assert!(clipboard.plan_paste(IVec3::ZERO, Some(1)).is_err());
}

#[test]
fn entity_without_id_is_skipped() {
    let malformed = EntitySnapshot {
        id: None,
        pos: Vec3::ZERO,
        nbt: Tag::compound([
            ("Pos", pos_list(Vec3::ZERO)),
            ("UUID", Tag::IntArray(vec![1, 2, 3, 4])),
        ]),
    };
    let clipboard = EntityClipboard::capture(vec![malformed], IVec3::ZERO, None).expect("capture");
    assert!(clipboard.is_empty());
}

#[test]
fn paste_plan_translates_and_strips_identity() {
    let mut clipboard = clipboard_of(&[IVec3::new(2, 1, 3)]);
    let plan = clipboard
        .plan_paste(IVec3::new(100, 64, 100), None)
        .expect("plan");

    assert_eq!(plan.len(), 1);
    let snapshot = &plan.entities[0];
    assert_eq!(snapshot.id, None);
    assert_eq!(snapshot.pos, Vec3::new(102.0, 65.0, 103.0));
    assert!(snapshot.nbt.get("UUID").is_none());
    let Some(Tag::List(pos)) = snapshot.nbt.get("Pos") else {
        panic!("Pos list");
    };
    assert_eq!(pos.len(), 3);
    assert_eq!(
        f64::from_bits(match pos[0] {
            Tag::Double(bits) => bits,
            ref other => panic!("expected double, got {other:?}"),
        }),
        102.0
    );

    // The clipboard itself is unchanged, so a second paste is independent.
    clipboard.flip(FlipAxis::NorthSouth);
    assert_eq!(clipboard.entries[0].relative, IVec3::new(-2, 1, 3));
}
