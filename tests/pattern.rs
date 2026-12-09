//! Pattern and mask parsing.
//!
//! These pin the textual grammar the rest of the engine speaks: canonical
//! block states, weighted alternatives and mask terms.

mod common;

use sunrise_worldedit::*;

#[test]
fn parses_simple_and_namespaced_block_states() {
    let simple = parse_block_state("stone").expect("simple state");
    assert!(
        simple.name == "minecraft:stone" || simple.name == "stone",
        "unexpected name {:?}",
        simple.name
    );
    assert!(simple.properties.is_empty());

    let namespaced = parse_block_state("minecraft:oak_planks").expect("namespaced state");
    assert_eq!(namespaced.name, "minecraft:oak_planks");
    assert!(namespaced.canonical().contains("oak_planks"));
}

#[test]
fn parses_properties_and_trims_whitespace_after_commas() {
    let state =
        parse_block_state("minecraft:oak_stairs[facing=north, shape=inner_left, half=bottom]")
            .expect("state with properties");
    assert_eq!(
        state.properties.get("facing").map(String::as_str),
        Some("north")
    );
    assert_eq!(
        state.properties.get("shape").map(String::as_str),
        Some("inner_left")
    );
    assert_eq!(
        state.properties.get("half").map(String::as_str),
        Some("bottom")
    );
    assert_eq!(
        state.canonical(),
        "minecraft:oak_stairs[facing=north,half=bottom,shape=inner_left]"
    );
}

#[test]
fn rejects_empty_and_malformed_block_states() {
    for bad in [
        "",
        "   ",
        "stone[",
        "stone]",
        "stone[facing]",
        "minecraft:stone[a=b",
    ] {
        assert!(
            parse_block_state(bad).is_err(),
            "expected {bad:?} to be rejected"
        );
    }
}

#[test]
fn parses_weighted_pattern_and_weights_to_one_hundred() {
    let pattern = parse_pattern("70%stone,30%cobblestone").expect("weighted pattern");
    assert_eq!(pattern.entries.len(), 2);
    assert_eq!(pattern.entries[0].weight, 70);
    assert_eq!(pattern.entries[1].weight, 30);
    assert_eq!(pattern.total_weight(), 100);
    assert!(pattern.entries[0].state.canonical().contains("stone"));
    assert!(pattern.entries[1].state.canonical().contains("cobblestone"));
}

#[test]
fn deterministic_pick_roll_respects_weights() {
    let pattern = parse_pattern("70%stone,30%cobblestone").expect("weighted pattern");
    let stone = pattern.pick_roll(0).expect("roll 0");
    let last_stone = pattern.pick_roll(69).expect("roll 69");
    let first_cobble = pattern.pick_roll(70).expect("roll 70");
    let last_cobble = pattern.pick_roll(99).expect("roll 99");

    assert!(stone.canonical().contains("stone"));
    assert_eq!(stone, last_stone);
    assert!(first_cobble.canonical().contains("cobblestone"));
    assert_eq!(first_cobble, last_cobble);
    // Rolls are taken modulo the total weight.
    assert_eq!(pattern.pick_roll(100), Some(stone));
}

#[test]
fn single_state_pattern_has_a_positive_weight() {
    let pattern = parse_pattern("minecraft:oak_stairs[facing=east]").expect("single pattern");
    assert_eq!(pattern.entries.len(), 1);
    assert!(pattern.total_weight() > 0);
    assert_eq!(
        pattern.pick_roll(0).map(|s| s.canonical()),
        Some("minecraft:oak_stairs[facing=east]".to_owned())
    );
}

#[test]
fn rejects_invalid_patterns() {
    for bad in ["", "   ", "stone[", "0%stone", "stone,,dirt"] {
        assert!(
            parse_pattern(bad).is_err(),
            "expected pattern {bad:?} to be rejected"
        );
    }
    // Individual zero weights are allowed; a zero *total* is not.
    assert!(parse_pattern("0%stone,0%dirt").is_err());
}

#[test]
fn parses_mask_or_terms_and_special_terms() {
    let or_terms = parse_mask("stone,dirt").expect("or mask");
    assert_eq!(or_terms.terms.len(), 2);

    let tag = parse_mask("#logs").expect("tag mask");
    assert_eq!(tag.terms.len(), 1);
    match &tag.terms[0] {
        MaskTerm::Tag(name) => assert!(name.contains("logs"), "tag was {name}"),
        other => panic!("expected a tag term, got {other:?}"),
    }

    let not_air = parse_mask("!air").expect("not-air mask");
    assert_eq!(not_air.terms, vec![MaskTerm::NotAir]);

    let any = parse_mask("*").expect("any mask");
    assert_eq!(any.terms, vec![MaskTerm::Any]);

    let air = parse_mask("air").expect("air mask");
    assert_eq!(air.terms, vec![MaskTerm::Air]);
}

#[test]
fn mask_terms_carry_parsed_states() {
    let mask = parse_mask("minecraft:oak_stairs[facing=north],dirt").expect("or mask");
    assert_eq!(mask.terms.len(), 2);
    match &mask.terms[0] {
        MaskTerm::State(state) => {
            assert_eq!(
                state.properties.get("facing").map(String::as_str),
                Some("north")
            );
        }
        other => panic!("expected a state term, got {other:?}"),
    }
    match &mask.terms[1] {
        MaskTerm::State(state) => assert!(state.canonical().contains("dirt")),
        other => panic!("expected a state term, got {other:?}"),
    }
}

#[test]
fn rejects_invalid_masks() {
    for bad in ["", "stone[", "!air,", ",stone"] {
        assert!(
            parse_mask(bad).is_err(),
            "expected mask {bad:?} to be rejected"
        );
    }
}

#[test]
fn parsed_state_knows_air_variants() {
    for air in ["air", "minecraft:air", "cave_air", "minecraft:void_air"] {
        assert!(common::dp(air).is_air(), "{air} should be air");
    }
    assert!(!common::dp("stone").is_air());
    assert_eq!(
        common::dp("stone").canonical(),
        common::dp("stone").canonical()
    );
}
