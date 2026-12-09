//! Quarter-turn rotation, mirroring and whole-structure transforms.

mod common;

use glam::IVec3;
use sunrise_worldedit::*;

fn state(input: &str) -> ParsedState {
    parse_block_state(input).expect("block state")
}

fn prop<'a>(state: &'a ParsedState, key: &str) -> Option<&'a str> {
    state.properties.get(key).map(String::as_str)
}

#[test]
fn stairs_facing_rotates_clockwise_and_keeps_shape() {
    let stairs = state("minecraft:oak_stairs[facing=north,shape=inner_left,half=bottom]");

    let east = rotate_state(&stairs, Rotation::Clockwise90);
    assert_eq!(prop(&east, "facing"), Some("east"));
    assert_eq!(prop(&east, "shape"), Some("inner_left"));
    assert_eq!(prop(&east, "half"), Some("bottom"));

    let south = rotate_state(&stairs, Rotation::Clockwise180);
    assert_eq!(prop(&south, "facing"), Some("south"));

    let west = rotate_state(&stairs, Rotation::Clockwise270);
    assert_eq!(prop(&west, "facing"), Some("west"));

    let unchanged = rotate_state(&stairs, Rotation::None);
    assert_eq!(unchanged, stairs);
}

#[test]
fn rotation_composes_by_steps() {
    let stairs = state("minecraft:oak_stairs[facing=north]");
    let once = rotate_state(&stairs, Rotation::Clockwise90);
    let twice = rotate_state(&once, Rotation::Clockwise90);
    assert_eq!(twice, rotate_state(&stairs, Rotation::Clockwise180));
    let from_degrees = Rotation::from_degrees(270).expect("270 degrees");
    assert_eq!(
        rotate_state(&stairs, from_degrees),
        rotate_state(&stairs, Rotation::Clockwise270)
    );
    assert!(Rotation::from_degrees(45).is_none());
}

#[test]
fn flip_swaps_stair_inner_corners() {
    let inner_left = state("minecraft:oak_stairs[facing=west,shape=inner_left,half=bottom]");
    for axis in [FlipAxis::NorthSouth, FlipAxis::EastWest] {
        let flipped = flip_state(&inner_left, axis);
        assert_eq!(
            prop(&flipped, "shape"),
            Some("inner_right"),
            "flip {axis:?} should swap the inner corner"
        );
        assert_eq!(
            prop(&flipped, "half"),
            Some("bottom"),
            "flip should keep the half"
        );
    }

    let inner_right = state("minecraft:oak_stairs[facing=east,shape=inner_right,half=bottom]");
    let flipped = flip_state(&inner_right, FlipAxis::NorthSouth);
    assert_eq!(prop(&flipped, "shape"), Some("inner_left"));
}

#[test]
fn log_axis_swaps_on_ninety_degrees() {
    let x_log = state("minecraft:oak_log[axis=x]");
    let z_log = rotate_state(&x_log, Rotation::Clockwise90);
    assert_eq!(prop(&z_log, "axis"), Some("z"));

    let back = rotate_state(&z_log, Rotation::Clockwise270);
    assert_eq!(prop(&back, "axis"), Some("x"));

    // Rotating around the vertical axis leaves a y log alone.
    let y_log = state("minecraft:oak_log[axis=y]");
    assert_eq!(
        prop(&rotate_state(&y_log, Rotation::Clockwise90), "axis"),
        Some("y")
    );
}

#[test]
fn rail_shape_rotates_with_the_structure() {
    let north_south = state("minecraft:rail[shape=north_south]");
    let east_west = rotate_state(&north_south, Rotation::Clockwise90);
    assert_eq!(prop(&east_west, "shape"), Some("east_west"));

    let back = rotate_state(&east_west, Rotation::Clockwise270);
    assert_eq!(prop(&back, "shape"), Some("north_south"));

    let curve = state("minecraft:rail[shape=north_east]");
    assert_eq!(
        prop(&rotate_state(&curve, Rotation::Clockwise90), "shape"),
        Some("south_east")
    );
}

#[test]
fn sign_rotation_adds_four_per_quarter_turn() {
    let sign = state("minecraft:oak_sign[rotation=3,waterlogged=false]");
    let rotated = rotate_state(&sign, Rotation::Clockwise90);
    assert_eq!(prop(&rotated, "rotation"), Some("7"));
    // 7 + 4 = 11, still in range.
    assert_eq!(
        prop(&rotate_state(&rotated, Rotation::Clockwise90), "rotation"),
        Some("11")
    );
    // Wrap-around: 15 + 4 = 3 (mod 16).
    let wrapped = state("minecraft:oak_sign[rotation=15]");
    assert_eq!(
        prop(&rotate_state(&wrapped, Rotation::Clockwise90), "rotation"),
        Some("3")
    );
}

#[test]
fn door_hinge_swaps_when_flipped() {
    let door =
        state("minecraft:oak_door[facing=north,hinge=left,half=lower,open=false,powered=false]");
    let flipped = flip_state(&door, FlipAxis::NorthSouth);
    assert_eq!(prop(&flipped, "hinge"), Some("right"));
    assert_eq!(prop(&flipped, "half"), Some("lower"));
}

#[test]
fn transform_module_swaps_x_and_z_for_ninety_degrees() {
    let mut module = ModularBlock::new("rot", IVec3::new(2, 1, 3));
    module
        .set_state(IVec3::new(0, 0, 0), "minecraft:stone")
        .unwrap();
    module
        .set_state(IVec3::new(1, 0, 0), "minecraft:dirt")
        .unwrap();
    module
        .set_state(IVec3::new(0, 0, 1), "minecraft:gold_block")
        .unwrap();
    module
        .set_state(IVec3::new(1, 0, 2), "minecraft:chest")
        .unwrap();
    let nbt = common::chest_nbt(IVec3::new(1, 0, 2), "loot");
    module.set_block_entity(IVec3::new(1, 0, 2), nbt);

    let before: Vec<String> = (0..module.cell_count())
        .filter_map(|i| {
            let pos = module.position_of(i)?;
            Some(module.state_at(pos)?.to_owned())
        })
        .collect();

    transform_module(&mut module, StateTransform::rotated(Rotation::Clockwise90))
        .expect("transform");

    assert_eq!(
        module.size,
        IVec3::new(3, 1, 2),
        "x and z swap on a quarter turn"
    );
    assert_eq!(module.cell_count(), 6);

    // The block entity moved with its block, and its NBT coordinates follow.
    assert_eq!(module.block_entities.len(), 1);
    let (pos, tag) = &module.block_entities[0];
    assert_eq!(
        common::nbt_get_str(tag, "id").as_deref(),
        Some("minecraft:chest")
    );
    assert_eq!(
        module.state_at(*pos).map(common::state_name),
        Some("minecraft:chest")
    );
    assert_eq!(common::nbt_get_int(tag, "x"), Some(pos.x));
    assert_eq!(common::nbt_get_int(tag, "y"), Some(pos.y));
    assert_eq!(common::nbt_get_int(tag, "z"), Some(pos.z));

    // No cell lost its state.
    let after: Vec<String> = (0..module.cell_count())
        .filter_map(|i| {
            let pos = module.position_of(i)?;
            Some(module.state_at(pos)?.to_owned())
        })
        .collect();
    assert_eq!(before.len(), after.len());
    for wanted in ["stone", "dirt", "gold_block", "chest"] {
        assert!(
            after.iter().any(|s| s.contains(wanted)),
            "state {wanted} disappeared: {after:?}"
        );
    }
}

#[test]
fn transform_module_keeps_size_for_a_half_turn_and_moves_cells() {
    let mut module = ModularBlock::new("half", IVec3::new(2, 1, 3));
    module
        .set_state(IVec3::new(0, 0, 0), "minecraft:stone")
        .unwrap();
    module
        .set_state(IVec3::new(1, 0, 2), "minecraft:chest")
        .unwrap();
    module.set_block_entity(
        IVec3::new(1, 0, 2),
        common::chest_nbt(IVec3::new(1, 0, 2), "loot"),
    );

    transform_module(&mut module, StateTransform::rotated(Rotation::Clockwise180))
        .expect("transform");

    assert_eq!(module.size, IVec3::new(2, 1, 3));
    // The corner cell moved to the opposite corner.
    assert_eq!(
        module.state_at(IVec3::new(0, 0, 0)).map(common::state_name),
        Some("minecraft:chest")
    );
    assert_eq!(
        module.state_at(IVec3::new(1, 0, 2)).map(common::state_name),
        Some("minecraft:stone")
    );
}

#[test]
fn modular_block_transform_matches_free_function() {
    let mut a = ModularBlock::new("a", IVec3::new(2, 1, 3));
    a.set_state(IVec3::new(0, 0, 0), "minecraft:stone").unwrap();
    a.set_state(IVec3::new(1, 0, 2), "minecraft:chest").unwrap();
    let mut b = a.clone();

    let transform = StateTransform {
        rotation: Rotation::Clockwise90,
        flip: Some(FlipAxis::NorthSouth),
    };
    a.transform(transform).expect("method transform");
    transform_module(&mut b, transform).expect("free transform");
    assert_eq!(a, b);
}
