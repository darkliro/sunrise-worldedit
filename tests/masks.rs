//! The mask expression grammar and the platform mask context.
//!
//! Masks are the gate every replace/count/paste-source operation uses, so these
//! pin their boolean semantics, special terms and the `MaskContext` facts.

mod common;

use sunrise_worldedit::pattern::mask_matches_with;
use sunrise_worldedit::*;

fn matches(pattern: &str, state: &str) -> bool {
    mask_matches(&common::mask(pattern), &common::dp(state))
}

#[test]
fn not_terms_negate_a_single_state_or_air() {
    for (pattern, state, expected) in [
        ("!stone", "minecraft:stone", false),
        ("!stone", "minecraft:dirt", true),
        ("!stone", "minecraft:oak_stairs", true),
        ("!air", "minecraft:stone", true),
        ("!air", "minecraft:air", false),
        ("!air", "minecraft:cave_air", false),
    ] {
        assert_eq!(
            matches(pattern, state),
            expected,
            "{pattern:?} against {state:?}"
        );
    }
}

#[test]
fn or_terms_accept_either_spelling() {
    for pattern in ["stone|dirt", "stone,dirt"] {
        assert!(matches(pattern, "minecraft:stone"), "{pattern:?}");
        assert!(matches(pattern, "minecraft:dirt"), "{pattern:?}");
        assert!(!matches(pattern, "minecraft:gold_block"), "{pattern:?}");
    }
}

#[test]
fn and_binds_tighter_than_or() {
    // `stone&!oak_stairs` can only accept stone, never oak stairs.
    assert!(matches("stone&!oak_stairs", "minecraft:stone"));
    assert!(!matches("stone&!oak_stairs", "minecraft:oak_stairs"));
    assert!(!matches("stone&!oak_stairs", "minecraft:dirt"));
}

#[test]
fn xor_rejects_the_overlap_of_both_sides() {
    // `* ^ stone` matches everything except stone.
    assert!(!matches("*^stone", "minecraft:stone"));
    assert!(matches("*^stone", "minecraft:dirt"));
    assert!(matches("*^stone", "minecraft:air"));
}

#[test]
fn parentheses_override_precedence() {
    let pattern = "(stone|dirt)&!stone";
    assert!(matches(pattern, "minecraft:dirt"));
    assert!(!matches(pattern, "minecraft:stone"));
    assert!(!matches(pattern, "minecraft:gold_block"));
}

#[test]
fn chance_percentages_are_deterministic_bounds() {
    assert!(
        matches("%100stone", "minecraft:stone"),
        "100% must always pass the state check"
    );
    assert!(!matches("%100stone", "minecraft:dirt"));
    assert!(
        !matches("%0stone", "minecraft:stone"),
        "0% must never pass, even at roll 0"
    );
    assert!(!matches("%0stone", "minecraft:air"));
}

#[test]
fn special_hashtag_terms_use_the_builtin_context() {
    assert!(matches("#existing", "minecraft:stone"));
    assert!(!matches("#existing", "minecraft:air"));

    // The built-in conservative table treats every non-air block as solid and
    // opaque.
    assert!(matches("#solid", "minecraft:stone"));
    assert!(!matches("#solid", "minecraft:air"));
    assert!(matches("#opaque", "minecraft:stone"));
    assert!(!matches("#opaque", "minecraft:air"));
}

#[test]
fn builtin_tags_match_both_namespaced_spellings() {
    for tag in ["#logs", "#minecraft:logs"] {
        assert!(matches(tag, "minecraft:oak_log"), "{tag:?}");
        assert!(matches(tag, "minecraft:stripped_oak_wood"), "{tag:?}");
        assert!(!matches(tag, "minecraft:stone"), "{tag:?}");
    }
}

#[test]
fn invalid_masks_are_rejected() {
    for bad in ["", "stone&", "%101stone", "(stone"] {
        assert!(
            parse_mask(bad).is_err(),
            "expected mask {bad:?} to be rejected"
        );
    }
}

struct CustomContext;

impl MaskContext for CustomContext {
    fn has_tag(&self, state: &ParsedState, tag: &str) -> bool {
        tag == "custom:magic" && state.name == "custom:gem"
    }

    fn is_solid(&self, state: &ParsedState) -> Option<bool> {
        Some(state.name == "custom:rock")
    }

    fn is_liquid(&self, state: &ParsedState) -> Option<bool> {
        Some(state.name == "custom:water")
    }
}

#[test]
fn mask_matches_with_uses_the_supplied_context() {
    let context = CustomContext;
    let magic = common::mask("#custom:magic");
    let solid = common::mask("#solid");
    let liquid = common::mask("#liquid");

    let gem = common::dp("custom:gem");
    let rock = common::dp("custom:rock");
    let water = common::dp("custom:water");
    let stone = common::dp("minecraft:stone");

    assert!(mask_matches_with(&magic, &gem, &context, 0));
    assert!(!mask_matches_with(&magic, &rock, &context, 0));

    assert!(mask_matches_with(&solid, &rock, &context, 0));
    assert!(!mask_matches_with(&solid, &stone, &context, 0));

    assert!(mask_matches_with(&liquid, &water, &context, 0));
    assert!(!mask_matches_with(&liquid, &stone, &context, 0));
}

#[test]
fn chance_uses_the_caller_roll() {
    let mask = common::mask("%50stone");
    let stone = common::dp("minecraft:stone");
    assert!(mask_matches_with(&mask, &stone, &CustomContext, 0));
    assert!(mask_matches_with(&mask, &stone, &CustomContext, 49));
    assert!(!mask_matches_with(&mask, &stone, &CustomContext, 50));
}

#[test]
fn simple_masks_still_populate_terms() {
    assert_eq!(common::mask("stone|dirt").terms.len(), 2);
    assert_eq!(common::mask("stone,dirt").terms.len(), 2);
    assert_eq!(common::mask("!air").terms, vec![MaskTerm::NotAir]);
    assert_eq!(common::mask("*").terms, vec![MaskTerm::Any]);
    assert_eq!(common::mask("any").terms, vec![MaskTerm::Any]);
    assert_eq!(common::mask("air").terms, vec![MaskTerm::Air]);
    assert_eq!(common::mask("#existing").terms, vec![MaskTerm::NotAir]);

    // A complex mask relies on `expr`; no flat term list is invented for it.
    assert!(common::mask("!stone").terms.is_empty());
}
