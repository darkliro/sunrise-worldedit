//! Rotation/mirror parity for vanilla and modded block states.
//!
//! These pin the data-driven rule registry: every representative vanilla
//! property family, the modded fallbacks, and the algebraic properties the
//! transforms must satisfy.

mod common;

use glam::IVec3;
use sunrise_worldedit::*;

fn state(input: &str) -> ParsedState {
    parse_block_state(input).expect("block state")
}

fn prop<'a>(state: &'a ParsedState, key: &str) -> Option<&'a str> {
    state.properties.get(key).map(String::as_str)
}

/// Rotate a single block state through the clipboard path, which is the public
/// entry point for X/Z rotations.
fn rotate3_via_clipboard(input: &str, rotation: Rotation3) -> ParsedState {
    let mut block = ModularBlock::new("rotation-parity", IVec3::ONE);
    block.set_state(IVec3::ZERO, input).expect("set state");
    let mut clipboard = Clipboard::with_source_min(block, IVec3::ZERO, IVec3::ZERO, common::WORLD);
    EditEngine::default()
        .rotate_clipboard3(&mut clipboard, rotation)
        .expect("rotate");
    let rotated = clipboard
        .block
        .state_at(IVec3::ZERO)
        .expect("rotated state");
    state(rotated)
}

/// States covering every rule family plus unknown modded properties.
const SAMPLES: &[&str] = &[
    "minecraft:oak_stairs[facing=west,shape=outer_left,half=bottom,waterlogged=false]",
    "minecraft:oak_door[facing=north,hinge=left,half=lower,open=true,powered=false]",
    "minecraft:oak_trapdoor[facing=east,half=top,open=false,powered=false,waterlogged=false]",
    "minecraft:oak_fence_gate[facing=south,in_wall=false,open=true,powered=false]",
    "minecraft:chest[facing=north,type=left,waterlogged=false]",
    "minecraft:barrel[facing=down,open=false]",
    "minecraft:piston[facing=up,extended=true]",
    "minecraft:observer[facing=west,powered=true]",
    "minecraft:dispenser[facing=south,triggered=false]",
    "minecraft:hopper[facing=east,enabled=true]",
    "minecraft:oak_log[axis=x]",
    "minecraft:rail[shape=ascending_east,waterlogged=false]",
    "minecraft:powered_rail[shape=north_east,powered=true,waterlogged=false]",
    "minecraft:oak_sign[rotation=13,waterlogged=false]",
    "minecraft:oak_wall_sign[facing=west,waterlogged=false]",
    "minecraft:jigsaw[orientation=north_up]",
    "minecraft:red_bed[facing=east,part=head,occupied=false]",
    "minecraft:campfire[facing=south,lit=true,signal_fire=false,waterlogged=false]",
    "minecraft:bell[facing=west,attachment=floor,powered=false]",
    "minecraft:comparator[facing=north,powered=false,mode=compare]",
    "minecraft:repeater[facing=east,delay=2,locked=false,powered=true]",
    "minecraft:oak_wall[east=tall,north=low,south=none,up=true,waterlogged=false,west=tall]",
    "minecraft:oak_fence[north=true,east=false,south=true,west=false,waterlogged=false]",
    "minecraft:pointed_dripstone[vertical_direction=down,thickness=tip,waterlogged=false]",
    "mod:custom_pipe[facing=up,io_mode=both,rotor=clockwise]",
    "mod:custom_connector[attach=north,enabled=true]",
    "mod:custom_axis[axis=z,powered=true]",
];

#[test]
fn four_quarter_turns_are_identity_on_every_axis() {
    let quarter_turns = [
        Rotation3::y(Rotation::Clockwise90),
        Rotation3::new(Rotation::None, Rotation::Clockwise90, Rotation::None),
        Rotation3::new(Rotation::None, Rotation::None, Rotation::Clockwise90),
    ];
    for sample in SAMPLES {
        let original = state(sample);
        for rotation in quarter_turns {
            let mut current = original.clone();
            for _ in 0..4 {
                current = rotate3_via_clipboard(&current.canonical(), rotation);
            }
            assert_eq!(
                current, original,
                "four quarter turns about one axis must restore {sample}"
            );
        }
    }
}

#[test]
fn flipping_twice_about_the_same_plane_is_identity() {
    for sample in SAMPLES {
        let original = state(sample);
        for axis in [FlipAxis::NorthSouth, FlipAxis::EastWest, FlipAxis::UpDown] {
            let once = flip_state(&original, axis);
            let twice = flip_state(&once, axis);
            assert_eq!(twice, original, "flip {axis:?} twice must restore {sample}");
        }
    }
}

#[test]
fn two_perpendicular_flips_match_a_half_turn() {
    for sample in SAMPLES {
        let original = state(sample);
        let flipped = flip_state(
            &flip_state(&original, FlipAxis::NorthSouth),
            FlipAxis::EastWest,
        );
        assert_eq!(
            flipped,
            rotate_state(&original, Rotation::Clockwise180),
            "mostly-south plus mostly-east flips must equal a 180 turn for {sample}"
        );
    }
}

#[test]
fn quarter_turns_compose_like_addition() {
    for sample in SAMPLES {
        let original = state(sample);
        let once = rotate_state(&original, Rotation::Clockwise90);
        let twice = rotate_state(&once, Rotation::Clockwise90);
        assert_eq!(twice, rotate_state(&original, Rotation::Clockwise180));
        let thrice = rotate_state(&twice, Rotation::Clockwise90);
        assert_eq!(thrice, rotate_state(&original, Rotation::Clockwise270));
        assert_eq!(
            rotate_state(&thrice, Rotation::Clockwise90),
            original,
            "four quarter turns must restore {sample}"
        );
    }
}

#[test]
fn multi_face_connections_move_with_the_rotation() {
    let wall = state("minecraft:oak_wall[east=tall,north=low,south=none,up=true,west=tall]");
    let rotated = rotate_state(&wall, Rotation::Clockwise90);
    // north -> east, east -> south, south -> west, west -> north.
    assert_eq!(prop(&rotated, "east"), Some("low"));
    assert_eq!(prop(&rotated, "south"), Some("tall"));
    assert_eq!(prop(&rotated, "west"), Some("none"));
    assert_eq!(prop(&rotated, "north"), Some("tall"));
    assert_eq!(prop(&rotated, "up"), Some("true"));

    let fence = state("minecraft:oak_fence[north=true,east=false,south=true,west=false]");
    let flipped = flip_state(&fence, FlipAxis::NorthSouth);
    assert_eq!(prop(&flipped, "north"), Some("true"));
    assert_eq!(prop(&flipped, "east"), Some("false"));
    assert_eq!(prop(&flipped, "south"), Some("true"));
    assert_eq!(prop(&flipped, "west"), Some("false"));
}

#[test]
fn chest_type_and_facing_follow_worldedit_mirroring() {
    let chest = state("minecraft:chest[facing=north,type=left]");

    let rotated = rotate_state(&chest, Rotation::Clockwise90);
    assert_eq!(prop(&rotated, "facing"), Some("east"));
    assert_eq!(
        prop(&rotated, "type"),
        Some("left"),
        "rotation keeps a chest's left/right relationship"
    );

    let flipped = flip_state(&chest, FlipAxis::NorthSouth);
    assert_eq!(prop(&flipped, "facing"), Some("north"));
    assert_eq!(
        prop(&flipped, "type"),
        Some("right"),
        "a horizontal mirror swaps chest type"
    );

    let slab = state("minecraft:oak_slab[type=bottom,waterlogged=false]");
    assert_eq!(
        prop(&flip_state(&slab, FlipAxis::UpDown), "type"),
        Some("top")
    );
    assert_eq!(
        prop(&flip_state(&slab, FlipAxis::NorthSouth), "type"),
        Some("bottom")
    );
}

#[test]
fn sign_rotation_mirrors_differ_per_plane() {
    let sign = state("minecraft:oak_sign[rotation=3]");
    assert_eq!(
        prop(&flip_state(&sign, FlipAxis::NorthSouth), "rotation"),
        Some("13")
    );
    assert_eq!(
        prop(&flip_state(&sign, FlipAxis::EastWest), "rotation"),
        Some("5")
    );
    assert_eq!(
        prop(&flip_state(&sign, FlipAxis::UpDown), "rotation"),
        Some("3")
    );
    assert_eq!(
        prop(&rotate_state(&sign, Rotation::Clockwise90), "rotation"),
        Some("7")
    );
}

#[test]
fn six_way_facing_turns_vertically_only_under_x_and_z() {
    let piston = state("minecraft:piston[facing=up,extended=true]");
    assert_eq!(
        prop(&rotate_state(&piston, Rotation::Clockwise90), "facing"),
        Some("up"),
        "a Y turn has no vertical component"
    );
    let x_turn = rotate3_via_clipboard(
        &piston.canonical(),
        Rotation3::new(Rotation::None, Rotation::Clockwise90, Rotation::None),
    );
    assert_eq!(prop(&x_turn, "facing"), Some("south"));
    assert_eq!(prop(&x_turn, "extended"), Some("true"));

    let barrel = state("minecraft:barrel[facing=down,open=true]");
    assert_eq!(
        prop(&rotate_state(&barrel, Rotation::Clockwise90), "facing"),
        Some("down")
    );

    let hopper = state("minecraft:hopper[facing=north,enabled=true]");
    let x_turn = rotate3_via_clipboard(
        &hopper.canonical(),
        Rotation3::new(Rotation::None, Rotation::Clockwise90, Rotation::None),
    );
    assert_eq!(
        prop(&x_turn, "facing"),
        Some("north"),
        "a hopper cannot face up, so the state keeps its original facing"
    );

    let down_hopper = state("minecraft:hopper[facing=down,enabled=true]");
    let x_turn = rotate3_via_clipboard(
        &down_hopper.canonical(),
        Rotation3::new(Rotation::None, Rotation::Clockwise90, Rotation::None),
    );
    assert_eq!(prop(&x_turn, "facing"), Some("north"));
}

#[test]
fn horizontal_only_facing_never_gains_a_vertical_value() {
    let stairs = state("minecraft:oak_stairs[facing=north,shape=straight,half=bottom]");
    let x_turn = rotate3_via_clipboard(
        &stairs.canonical(),
        Rotation3::new(Rotation::None, Rotation::Clockwise90, Rotation::None),
    );
    assert_eq!(
        prop(&x_turn, "facing"),
        Some("north"),
        "stairs cannot face up, so the state keeps its horizontal facing"
    );
    assert_eq!(prop(&x_turn, "half"), Some("bottom"));
    assert_eq!(prop(&x_turn, "shape"), Some("straight"));
}

#[test]
fn jigsaw_orientation_normalises_a_downward_top() {
    let jigsaw = state("minecraft:jigsaw[orientation=north_up]");
    assert_eq!(
        prop(&rotate_state(&jigsaw, Rotation::Clockwise90), "orientation"),
        Some("east_up")
    );
    assert_eq!(
        prop(&flip_state(&jigsaw, FlipAxis::UpDown), "orientation"),
        Some("north_up"),
        "jigsaw orientations have no `*_down` top"
    );
    let x_turn = rotate3_via_clipboard(
        &jigsaw.canonical(),
        Rotation3::new(Rotation::None, Rotation::Clockwise180, Rotation::None),
    );
    assert_eq!(prop(&x_turn, "orientation"), Some("south_up"));
}

#[test]
fn rail_helpers_and_half_semantics() {
    let ascending = state("minecraft:rail[shape=ascending_east]");
    assert_eq!(
        prop(&flip_state(&ascending, FlipAxis::UpDown), "shape"),
        Some("ascending_west"),
        "a vertical mirror reverses an ascending rail"
    );
    let trapdoor = state("minecraft:oak_trapdoor[facing=east,half=top,open=false]");
    let flipped = flip_state(&trapdoor, FlipAxis::UpDown);
    assert_eq!(prop(&flipped, "half"), Some("bottom"));
    assert_eq!(prop(&flipped, "facing"), Some("east"));
    assert_eq!(prop(&flipped, "open"), Some("false"));
}

#[test]
fn door_hinge_and_open_survive_transforms() {
    let door = state("minecraft:oak_door[facing=north,hinge=left,half=upper,open=true]");
    let flipped = flip_state(&door, FlipAxis::EastWest);
    assert_eq!(prop(&flipped, "hinge"), Some("right"));
    assert_eq!(prop(&flipped, "open"), Some("true"));
    let vertical = flip_state(&door, FlipAxis::UpDown);
    assert_eq!(prop(&vertical, "hinge"), Some("left"));
    assert_eq!(
        prop(&vertical, "half"),
        Some("upper"),
        "door upper/lower halves are not stair bottom/top halves"
    );
}

#[test]
fn properties_without_direction_semantics_are_kept() {
    // A lantern has `hanging`, not `facing`; WorldEdit leaves it alone.
    let lantern = state("minecraft:lantern[hanging=true,waterlogged=false]");
    assert_eq!(flip_state(&lantern, FlipAxis::UpDown), lantern);

    // Bell attachment (floor/ceiling/wall) has no WorldEdit transform either.
    let bell = state("minecraft:bell[attachment=ceiling,facing=north,powered=false]");
    let flipped = flip_state(&bell, FlipAxis::UpDown);
    assert_eq!(prop(&flipped, "attachment"), Some("ceiling"));
    assert_eq!(prop(&flipped, "facing"), Some("north"));

    // Bed head/foot is not a top/bottom half and must not be swapped.
    let bed = state("minecraft:red_bed[facing=west,part=foot,occupied=false]");
    assert_eq!(
        prop(&flip_state(&bed, FlipAxis::UpDown), "part"),
        Some("foot")
    );
}

#[test]
fn modded_fallbacks_rotate_direction_like_values_and_preserve_the_rest() {
    let pipe = state("mod:custom_pipe[facing=up,io_mode=both,rotor=clockwise]");
    let rotated = rotate_state(&pipe, Rotation::Clockwise90);
    assert_eq!(prop(&rotated, "facing"), Some("up"));
    assert_eq!(prop(&rotated, "io_mode"), Some("both"));
    assert_eq!(prop(&rotated, "rotor"), Some("clockwise"));

    let connector = state("mod:custom_connector[attach=north,enabled=true]");
    assert_eq!(
        prop(&rotate_state(&connector, Rotation::Clockwise90), "attach"),
        Some("east"),
        "an unknown property with a direction value rotates"
    );
    assert_eq!(
        prop(&flip_state(&connector, FlipAxis::EastWest), "attach"),
        Some("south")
    );

    let axis = state("mod:custom_axis[axis=z,powered=true]");
    let turned = rotate3_via_clipboard(
        &axis.canonical(),
        Rotation3::new(Rotation::None, Rotation::Clockwise90, Rotation::None),
    );
    assert_eq!(prop(&turned, "axis"), Some("y"));
    assert_eq!(prop(&turned, "powered"), Some("true"));
}

#[test]
fn transform_module_rotates_states_and_block_entity_coordinates() {
    let mut module = ModularBlock::new("parity", IVec3::new(2, 1, 2));
    module
        .set_state(
            IVec3::new(0, 0, 0),
            "minecraft:chest[facing=north,type=left,waterlogged=false]",
        )
        .unwrap();
    module
        .set_state(
            IVec3::new(1, 0, 1),
            "minecraft:oak_trapdoor[facing=west,half=top,open=false]",
        )
        .unwrap();
    module.set_block_entity(
        IVec3::new(0, 0, 0),
        common::chest_nbt(IVec3::new(0, 0, 0), "parity"),
    );

    transform_module(
        &mut module,
        StateTransform {
            rotation: Rotation::Clockwise90,
            flip: Some(FlipAxis::NorthSouth),
        },
    )
    .expect("transform");

    assert_eq!(module.size, IVec3::new(2, 1, 2));
    let chest = module.state_at(IVec3::new(1, 0, 1)).expect("rotated chest");
    let chest = state(chest);
    assert_eq!(prop(&chest, "facing"), Some("east"));
    assert_eq!(prop(&chest, "type"), Some("right"));

    let trapdoor = module
        .state_at(IVec3::new(0, 0, 0))
        .expect("rotated trapdoor");
    let trapdoor = state(trapdoor);
    assert_eq!(prop(&trapdoor, "facing"), Some("south"));
    assert_eq!(prop(&trapdoor, "half"), Some("top"));

    assert_eq!(module.block_entities.len(), 1);
    let (pos, nbt) = &module.block_entities[0];
    assert_eq!(*pos, IVec3::new(1, 0, 1));
    assert_eq!(common::nbt_get_int(nbt, "x"), Some(1));
    assert_eq!(common::nbt_get_int(nbt, "y"), Some(0));
    assert_eq!(common::nbt_get_int(nbt, "z"), Some(1));
    assert_eq!(
        common::nbt_get_str(nbt, "CustomName").as_deref(),
        Some("parity")
    );
}

#[test]
fn clipboard_rotate_and_flip_transform_states_and_nbt() {
    let engine = EditEngine::default();
    let mut block = ModularBlock::new("clip", IVec3::new(2, 1, 1));
    block
        .set_state(
            IVec3::ZERO,
            "minecraft:red_bed[facing=east,part=head,occupied=false]",
        )
        .unwrap();
    block
        .set_state(
            IVec3::new(1, 0, 0),
            "minecraft:oak_sign[rotation=3,waterlogged=false]",
        )
        .unwrap();
    block.set_block_entity(
        IVec3::new(1, 0, 0),
        common::chest_nbt(IVec3::new(1, 0, 0), "clip"),
    );
    let mut clipboard = Clipboard::with_source_min(block, IVec3::ZERO, IVec3::ZERO, common::WORLD);

    engine
        .rotate_clipboard3(&mut clipboard, Rotation3::y(Rotation::Clockwise90))
        .expect("rotate clipboard");

    let bed = state(clipboard.block.state_at(IVec3::ZERO).unwrap());
    assert_eq!(prop(&bed, "facing"), Some("south"));
    assert_eq!(prop(&bed, "part"), Some("head"));
    let sign = state(clipboard.block.state_at(IVec3::new(0, 0, 1)).unwrap());
    assert_eq!(prop(&sign, "rotation"), Some("7"));

    assert_eq!(clipboard.block.block_entities.len(), 1);
    let (pos, nbt) = &clipboard.block.block_entities[0];
    assert_eq!(*pos, IVec3::new(0, 0, 1));
    assert_eq!(common::nbt_get_int(nbt, "x"), Some(0));
    assert_eq!(common::nbt_get_int(nbt, "z"), Some(1));

    engine
        .flip_clipboard(&mut clipboard, FlipAxis::NorthSouth)
        .expect("flip clipboard");
    let bed = state(clipboard.block.state_at(IVec3::ZERO).unwrap());
    assert_eq!(prop(&bed, "facing"), Some("south"));
    let chest = state(clipboard.block.state_at(IVec3::new(0, 0, 1)).unwrap());
    assert_eq!(
        chest.properties.get("rotation").map(String::as_str),
        Some("9")
    );
}
