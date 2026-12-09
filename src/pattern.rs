//! Block pattern and mask parsing, plus block-state rotation and mirroring.

use std::collections::BTreeMap;

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::types::{
    BlockMask, BlockPattern, BuiltinMaskContext, FlipAxis, MaskContext, MaskExpr, MaskTerm,
    ModularBlock, Nbt, ParsedState, Rotation, Rotation3, StateTransform, WeightedState,
};

/// The `minecraft:` namespace is implicit for bare names.
const DEFAULT_NAMESPACE: &str = "minecraft:";

fn parse_error(message: impl Into<String>) -> WorldEditError {
    WorldEditError::Parse(message.into())
}

fn normalize_name(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("{DEFAULT_NAMESPACE}{name}")
    }
}

fn normalize_tag(tag: &str) -> String {
    if tag.contains(':') {
        tag.to_owned()
    } else {
        format!("{DEFAULT_NAMESPACE}{tag}")
    }
}

/// Split on `separator`, ignoring separators nested inside `[..]`. Rejects
/// unbalanced brackets.
fn split_top_level(input: &str, separator: char) -> Result<Vec<&str>> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (index, ch) in input.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth < 0 {
                    return Err(parse_error("unbalanced brackets"));
                }
            }
            c if c == separator && depth == 0 => {
                parts.push(&input[start..index]);
                start = index + c.len_utf8();
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err(parse_error("unbalanced brackets"));
    }
    parts.push(&input[start..]);
    Ok(parts)
}

/// Parse a canonical block state: `stone`, `minecraft:stone` or
/// `oak_stairs[facing=north,half=bottom]`.
pub fn parse_block_state(input: &str) -> Result<ParsedState> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(parse_error("empty block state"));
    }

    let (name_part, properties_part) = match trimmed.find('[') {
        Some(open) => {
            let name = &trimmed[..open];
            let rest = &trimmed[open + 1..];
            let Some(body) = rest.strip_suffix(']') else {
                return Err(parse_error(format!("malformed block state `{trimmed}`")));
            };
            if body.contains(['[', ']']) {
                return Err(parse_error(format!("malformed block state `{trimmed}`")));
            }
            (name, Some(body))
        }
        None => {
            if trimmed.contains(']') {
                return Err(parse_error(format!("malformed block state `{trimmed}`")));
            }
            (trimmed, None)
        }
    };

    let name = name_part.trim();
    if name.is_empty() {
        return Err(parse_error("empty block name"));
    }
    if name.chars().any(|ch| {
        ch.is_whitespace()
            || matches!(
                ch,
                '[' | ']' | ',' | '=' | '%' | '!' | '&' | '^' | '|' | '(' | ')' | '#'
            )
    }) {
        return Err(parse_error(format!("invalid block name `{name}`")));
    }

    let mut properties = BTreeMap::new();
    if let Some(body) = properties_part {
        let body = body.trim();
        if !body.is_empty() {
            for entry in body.split(',') {
                let entry = entry.trim();
                if entry.is_empty() {
                    return Err(parse_error("empty block property"));
                }
                let Some((key, value)) = entry.split_once('=') else {
                    return Err(parse_error(format!("missing `=` in property `{entry}`")));
                };
                let key = key.trim();
                let value = value.trim();
                if key.is_empty() {
                    return Err(parse_error("empty block property key"));
                }
                if value.is_empty() {
                    return Err(parse_error(format!("empty value for property `{key}`")));
                }
                if properties
                    .insert(key.to_owned(), value.to_owned())
                    .is_some()
                {
                    return Err(parse_error(format!("duplicate block property `{key}`")));
                }
            }
        }
    }

    Ok(ParsedState {
        name: normalize_name(name),
        properties,
    })
}

/// Parse a comma-separated weighted pattern (`70%stone,30%cobblestone`).
///
/// An alternative without a weight has weight one. Percentages need not add up
/// to a hundred; only a zero total weight is rejected.
pub fn parse_pattern(input: &str) -> Result<BlockPattern> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(parse_error("empty block pattern"));
    }

    let mut entries = Vec::new();
    for part in split_top_level(trimmed, ',')? {
        let part = part.trim();
        if part.is_empty() {
            return Err(parse_error("empty block pattern alternative"));
        }

        let (weight, state_text) = match part.find('%') {
            Some(percent) => {
                let weight_text = part[..percent].trim();
                let rest = &part[percent + 1..];
                if weight_text.is_empty() {
                    return Err(parse_error(format!("missing weight in `{part}`")));
                }
                if rest.contains('%') {
                    return Err(parse_error(format!(
                        "malformed pattern alternative `{part}`"
                    )));
                }
                let weight = weight_text
                    .parse::<u32>()
                    .map_err(|_| parse_error(format!("invalid weight `{weight_text}`")))?;
                (weight, rest.trim())
            }
            None => (1, part),
        };

        if state_text.is_empty() {
            return Err(parse_error(format!("missing state in `{part}`")));
        }
        let state = parse_block_state(state_text)?;
        entries.push(WeightedState { state, weight });
    }

    let pattern = BlockPattern { entries };
    if pattern.total_weight() == 0 {
        return Err(parse_error("block pattern has zero total weight"));
    }
    Ok(pattern)
}

/// Recursive-descent parser for WorldEdit's mask grammar.
///
/// Precedence, tightest first: `!` (and `%chance`), `&`, `^`, then `|` / `,`.
/// Parentheses override. Operators stop at the end of a `[..]` property list,
/// so block states keep their comma-separated properties.
struct MaskParser<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> MaskParser<'a> {
    fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn peek(&self) -> Option<char> {
        self.input[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn parse(&mut self) -> Result<MaskExpr> {
        let expr = self.parse_or()?;
        self.skip_whitespace();
        if self.peek().is_some() {
            return Err(parse_error(format!(
                "unexpected trailing input in mask `{}`",
                &self.input[self.pos..]
            )));
        }
        Ok(expr)
    }

    fn parse_or(&mut self) -> Result<MaskExpr> {
        let mut left = self.parse_xor()?;
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('|') | Some(',') => {
                    self.bump();
                    let right = self.parse_xor()?;
                    left = MaskExpr::Or(Box::new(left), Box::new(right));
                }
                _ => return Ok(left),
            }
        }
    }

    fn parse_xor(&mut self) -> Result<MaskExpr> {
        let mut left = self.parse_and()?;
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('^') => {
                    self.bump();
                    let right = self.parse_and()?;
                    left = MaskExpr::Xor(Box::new(left), Box::new(right));
                }
                _ => return Ok(left),
            }
        }
    }

    fn parse_and(&mut self) -> Result<MaskExpr> {
        let mut left = self.parse_unary()?;
        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('&') => {
                    self.bump();
                    let right = self.parse_unary()?;
                    left = MaskExpr::And(Box::new(left), Box::new(right));
                }
                _ => return Ok(left),
            }
        }
    }

    fn parse_unary(&mut self) -> Result<MaskExpr> {
        self.skip_whitespace();
        match self.peek() {
            None => Err(parse_error("empty mask operand")),
            Some('!') => {
                self.bump();
                Ok(MaskExpr::Not(Box::new(self.parse_unary()?)))
            }
            Some('%') => {
                self.bump();
                self.skip_whitespace();
                let start = self.pos;
                while let Some(ch) = self.peek() {
                    if ch.is_ascii_digit() {
                        self.pos += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if self.pos == start {
                    return Err(parse_error("missing chance percentage"));
                }
                let text = &self.input[start..self.pos];
                let percent = text
                    .parse::<u32>()
                    .map_err(|_| parse_error(format!("invalid chance percentage `{text}`")))?;
                if percent > 100 {
                    return Err(parse_error(format!(
                        "chance percentage {percent} exceeds 100"
                    )));
                }
                Ok(MaskExpr::Chance(
                    percent as u8,
                    Box::new(self.parse_unary()?),
                ))
            }
            Some('(') => {
                self.bump();
                let inner = self.parse_or()?;
                self.skip_whitespace();
                if self.peek() != Some(')') {
                    return Err(parse_error("missing `)` in mask"));
                }
                self.bump();
                Ok(inner)
            }
            Some(')') | Some('&') | Some('^') | Some('|') | Some(',') => {
                Err(parse_error("empty mask operand"))
            }
            _ => self.parse_term(),
        }
    }

    fn parse_term(&mut self) -> Result<MaskExpr> {
        let start = self.pos;
        let mut depth = 0i32;
        while let Some(ch) = self.peek() {
            if depth == 0 && matches!(ch, '&' | '^' | '|' | ',' | '(' | ')') {
                break;
            }
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth < 0 {
                        return Err(parse_error("unbalanced brackets in mask"));
                    }
                }
                _ => {}
            }
            self.pos += ch.len_utf8();
        }
        if depth != 0 {
            return Err(parse_error("unbalanced brackets in mask"));
        }

        let token = self.input[start..self.pos].trim();
        if token.is_empty() {
            return Err(parse_error("empty mask term"));
        }

        if token == "*" || token == "any" {
            return Ok(MaskExpr::Any);
        }

        if let Some(rest) = token.strip_prefix('#') {
            let rest = rest.trim();
            if rest.is_empty() || rest.contains('#') {
                return Err(parse_error(format!("invalid block tag `{token}`")));
            }
            let local = rest.strip_prefix("minecraft:").unwrap_or(rest);
            return Ok(match local {
                "existing" => MaskExpr::Existing,
                "solid" => MaskExpr::Solid,
                "liquid" => MaskExpr::Liquid,
                "opaque" => MaskExpr::Opaque,
                _ => MaskExpr::Term(MaskTerm::Tag(normalize_tag(rest))),
            });
        }

        let state = parse_block_state(token)?;
        if state.is_air() {
            Ok(MaskExpr::Term(MaskTerm::Air))
        } else {
            Ok(MaskExpr::Term(MaskTerm::State(state)))
        }
    }
}

fn flatten_or<'a>(expr: &'a MaskExpr, out: &mut Vec<&'a MaskExpr>) {
    match expr {
        MaskExpr::Or(left, right) => {
            flatten_or(left, out);
            flatten_or(right, out);
        }
        other => out.push(other),
    }
}

fn expr_as_term(expr: &MaskExpr) -> Option<MaskTerm> {
    match expr {
        MaskExpr::Term(term) => Some(term.clone()),
        MaskExpr::Any => Some(MaskTerm::Any),
        MaskExpr::Existing => Some(MaskTerm::NotAir),
        MaskExpr::Not(inner) => match inner.as_ref() {
            MaskExpr::Term(MaskTerm::Air) => Some(MaskTerm::NotAir),
            _ => None,
        },
        _ => None,
    }
}

/// The top-level comma/OR terms when the expression is a pure OR of terms,
/// otherwise empty. Complex masks rely on `expr` alone.
fn collect_terms(expr: &MaskExpr) -> Vec<MaskTerm> {
    let mut branches = Vec::new();
    flatten_or(expr, &mut branches);
    let mut terms = Vec::with_capacity(branches.len());
    for branch in branches {
        match expr_as_term(branch) {
            Some(term) => terms.push(term),
            None => return Vec::new(),
        }
    }
    terms
}

/// Parse a WorldEdit mask expression.
///
/// Supports OR (`,` and `|`), AND (`&`), XOR (`^`), NOT (`!`), parentheses,
/// `%N<mask>` chance gates, `*`/`any`, `#existing`, `#solid`, `#liquid`,
/// `#opaque`, block tags (`#logs`, `#minecraft:logs`) and exact block states.
pub fn parse_mask(input: &str) -> Result<BlockMask> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(parse_error("empty block mask"));
    }

    let mut parser = MaskParser::new(trimmed);
    let expr = parser.parse()?;
    let terms = collect_terms(&expr);
    Ok(BlockMask {
        terms,
        expr: Some(expr),
    })
}

fn local_name(name: &str) -> &str {
    name.split_once(':').map_or(name, |(_, local)| local)
}

fn is_flower(local: &str) -> bool {
    matches!(
        local,
        "dandelion"
            | "poppy"
            | "blue_orchid"
            | "allium"
            | "azure_bluet"
            | "red_tulip"
            | "orange_tulip"
            | "white_tulip"
            | "pink_tulip"
            | "oxeye_daisy"
            | "cornflower"
            | "lily_of_the_valley"
            | "wither_rose"
            | "sunflower"
            | "lilac"
            | "rose_bush"
            | "peony"
            | "torchflower"
            | "pink_petals"
            | "spore_blossom"
    ) || local.ends_with("_tulip")
}

fn is_wood_material(local: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "oak_",
        "spruce_",
        "birch_",
        "jungle_",
        "acacia_",
        "dark_oak_",
        "mangrove_",
        "cherry_",
        "bamboo_",
        "crimson_",
        "warped_",
        "pale_oak_",
    ];
    PREFIXES.iter().any(|prefix| local.starts_with(prefix))
}

fn is_pickaxe_material(local: &str) -> bool {
    matches!(
        local,
        "stone"
            | "cobblestone"
            | "granite"
            | "diorite"
            | "andesite"
            | "deepslate"
            | "cobbled_deepslate"
            | "tuff"
            | "calcite"
            | "obsidian"
            | "netherrack"
            | "basalt"
            | "blackstone"
            | "end_stone"
            | "sandstone"
            | "red_sandstone"
            | "smooth_stone"
            | "mossy_cobblestone"
            | "glowstone"
            | "magma_block"
            | "terracotta"
            | "ice"
            | "packed_ice"
            | "blue_ice"
            | "amethyst_block"
            | "copper_ore"
            | "iron_ore"
            | "gold_ore"
            | "coal_ore"
            | "diamond_ore"
            | "emerald_ore"
            | "lapis_ore"
            | "redstone_ore"
            | "nether_gold_ore"
            | "nether_quartz_ore"
            | "ancient_debris"
    ) || local.ends_with("_ore")
        || local.ends_with("_stone")
        || local.ends_with("_bricks")
        || local.ends_with("_brick")
        || local.ends_with("_terracotta")
        || local.ends_with("_concrete")
        || local.ends_with("_deepslate")
        || local.ends_with("_sandstone")
        || local.ends_with("_basalt")
        || local.ends_with("_blackstone")
        || local.ends_with("_tuff")
}

fn is_axe_material(local: &str) -> bool {
    is_wood_material(local)
        || matches!(
            local,
            "crafting_table"
                | "bookshelf"
                | "chiseled_bookshelf"
                | "chest"
                | "trapped_chest"
                | "barrel"
                | "furnace"
                | "pumpkin"
                | "carved_pumpkin"
                | "jack_o_lantern"
                | "melon"
                | "ladder"
                | "note_block"
                | "jukebox"
                | "composter"
                | "beehive"
                | "bee_nest"
                | "cartography_table"
                | "fletching_table"
                | "smithing_table"
                | "loom"
                | "lectern"
                | "bamboo"
                | "vine"
                | "cocoa"
                | "mushroom_stem"
                | "brown_mushroom_block"
                | "red_mushroom_block"
        )
}

fn is_shovel_material(local: &str) -> bool {
    matches!(
        local,
        "dirt"
            | "grass_block"
            | "coarse_dirt"
            | "rooted_dirt"
            | "podzol"
            | "mycelium"
            | "farmland"
            | "dirt_path"
            | "sand"
            | "red_sand"
            | "gravel"
            | "clay"
            | "snow"
            | "snow_block"
            | "mud"
            | "muddy_mangrove_roots"
            | "soul_sand"
            | "soul_soil"
            | "moss_block"
            | "suspicious_sand"
            | "suspicious_gravel"
            | "powder_snow"
    ) || local.ends_with("_concrete_powder")
}

fn is_air_name(local: &str) -> bool {
    matches!(local, "air" | "cave_air" | "void_air")
}

fn is_rail(local: &str) -> bool {
    local == "rail" || local.ends_with("_rail")
}

fn is_crop(local: &str) -> bool {
    matches!(
        local,
        "wheat"
            | "carrots"
            | "potatoes"
            | "beetroots"
            | "torchflower_crop"
            | "pitcher_crop"
            | "nether_wart"
            | "sweet_berry_bush"
            | "cocoa"
    )
}

/// Whether a normalized block name belongs to a built-in vanilla block tag.
///
/// The `minecraft:` namespace on the tag is optional. Unknown tags (including
/// tags from mods) never match, so callers that know their registry should
/// supply their own [`MaskContext`].
pub fn builtin_tag_matches(tag: &str, name: &str) -> bool {
    let local = local_name(name);
    let tag = tag.strip_prefix("minecraft:").unwrap_or(tag);
    match tag {
        "air" => is_air_name(local),
        "logs" => {
            local.ends_with("_log")
                || local.ends_with("_wood")
                || local.ends_with("_stem")
                || local.ends_with("_hyphae")
                || local.starts_with("stripped_")
        }
        "planks" => local.ends_with("_planks"),
        "stone_bricks" => local == "stone_bricks" || local.ends_with("_bricks"),
        "wool" => local.ends_with("_wool"),
        "wool_carpets" => local.ends_with("_carpet"),
        "leaves" => local.ends_with("_leaves"),
        "flowers" => is_flower(local),
        "tall_flowers" => matches!(local, "sunflower" | "lilac" | "rose_bush" | "peony"),
        "saplings" => local.ends_with("_sapling"),
        "crops" => is_crop(local),
        "rails" => is_rail(local),
        "signs" => local.ends_with("_sign"),
        "doors" => local.ends_with("_door"),
        "trapdoors" => local.ends_with("_trapdoor"),
        "buttons" => local.ends_with("_button"),
        "pressure_plates" => local.ends_with("_pressure_plate"),
        "fences" => local.ends_with("_fence"),
        "fence_gates" => local.ends_with("_fence_gate"),
        "walls" => local.ends_with("_wall"),
        "stairs" => local.ends_with("_stairs"),
        "slabs" => local.ends_with("_slab"),
        "shulker_boxes" => local.ends_with("_shulker_box"),
        "banners" => local.ends_with("_banner"),
        "beds" => local.ends_with("_bed"),
        "candles" => local.ends_with("_candle"),
        "terracotta" => local == "terracotta" || local.ends_with("_terracotta"),
        "concrete" => local.ends_with("_concrete"),
        "concrete_powders" => local.ends_with("_concrete_powder"),
        "glass" => local == "glass" || local.ends_with("_glass"),
        "glass_panes" => local == "glass_pane" || local.ends_with("_glass_pane"),
        "ores" => local.ends_with("_ore"),
        "coal_ores" => matches!(local, "coal_ore" | "deepslate_coal_ore"),
        "iron_ores" => matches!(local, "iron_ore" | "deepslate_iron_ore"),
        "copper_ores" => matches!(local, "copper_ore" | "deepslate_copper_ore"),
        "gold_ores" => matches!(local, "gold_ore" | "deepslate_gold_ore" | "nether_gold_ore"),
        "redstone_ores" => matches!(local, "redstone_ore" | "deepslate_redstone_ore"),
        "lapis_ores" => matches!(local, "lapis_ore" | "deepslate_lapis_ore"),
        "diamond_ores" => matches!(local, "diamond_ore" | "deepslate_diamond_ore"),
        "emerald_ores" => matches!(local, "emerald_ore" | "deepslate_emerald_ore"),
        "beacon_base_blocks" => matches!(
            local,
            "iron_block" | "gold_block" | "diamond_block" | "emerald_block" | "netherite_block"
        ),
        "base_stone_overworld" => matches!(
            local,
            "stone" | "granite" | "diorite" | "andesite" | "tuff" | "deepslate"
        ),
        "base_stone_nether" => matches!(local, "netherrack" | "basalt" | "blackstone"),
        "dirt" => matches!(
            local,
            "dirt"
                | "grass_block"
                | "podzol"
                | "coarse_dirt"
                | "mycelium"
                | "rooted_dirt"
                | "moss_block"
                | "mud"
                | "muddy_mangrove_roots"
        ),
        "sand" => matches!(local, "sand" | "red_sand"),
        "climbable" => matches!(
            local,
            "ladder"
                | "vine"
                | "scaffolding"
                | "twisting_vines"
                | "twisting_vines_plant"
                | "weeping_vines"
                | "weeping_vines_plant"
                | "cave_vines"
                | "cave_vines_plant"
        ),
        "mineable/pickaxe" => is_pickaxe_material(local),
        "mineable/axe" => is_axe_material(local),
        "mineable/shovel" => is_shovel_material(local),
        _ => false,
    }
}

/// Whether `state` is accepted by `mask`, using the built-in context and roll 0.
pub fn mask_matches(mask: &BlockMask, state: &ParsedState) -> bool {
    mask.matches(state, &BuiltinMaskContext, 0)
}

/// Whether `state` is accepted by `mask` with a caller context and a
/// deterministic `0..100` roll (used by [`MaskExpr::Chance`]).
pub fn mask_matches_with(
    mask: &BlockMask,
    state: &ParsedState,
    context: &dyn MaskContext,
    roll: u8,
) -> bool {
    mask.matches(state, context, roll)
}

// ---------------------------------------------------------------------------
// Block-state transform rules
// ---------------------------------------------------------------------------
//
// State properties are transformed by a small rule registry: a rule matches a
// property name (optionally only for some blocks) and says what the value
// means. Adding a new vanilla property is a table row, not a new match arm.
//
// The rules follow what WorldEdit does through the platform's block-state
// rotate/mirror: directions are pushed through the 3D transform, then clamped
// back to the values the property actually has. Properties whose value set we
// cannot know (modded blocks) fall back to direction-like value detection.
//
// Deliberately left unchanged, matching WorldEdit (or because no vanilla
// transform defines them): `open`, `waterlogged`, `powered`, `extended`,
// `triggered`, `occupied`, `conditional`, `in_wall`, `lit`, `locked`, `delay`,
// `distance`, `hatch`, `tilt`, `thickness`, bell/hanging-sign `attachment`,
// lever/button `face`, lantern `hanging`, bed/tall-plant `part`, and a sign's
// 0..15 `rotation` under an X/Z rotation. Some are physically mirrorable but
// vanilla has no state for the result, so leaving them is the honest choice.

/// The directions a `facing`-style property may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirectionSpace {
    /// Only the four horizontal directions (`stairs`, doors, chests, ...).
    Horizontal,
    /// The four horizontal directions plus `down`, e.g. a hopper.
    NoUp,
    /// All six directions (`piston`, `observer`, `dispenser`, ...).
    SixWay,
}

/// How a property value moves under a block-state transform.
#[derive(Clone, Copy, Debug)]
enum RuleKind {
    Direction(DirectionSpace),
    /// `x` / `y` / `z` axis.
    Axis,
    /// A `front_top` pair, as used by jigsaws and crafters.
    Orientation,
    /// A sign or banner `rotation` index in `0..16`.
    RotationIndex,
    /// A `shape` whose family is recognised from its value.
    Shape,
    /// Stairs `shape` (`straight`, `inner_left`, ...).
    StairShape,
    /// Rail `shape` (`north_south`, `ascending_east`, ...).
    RailShape,
    /// `bottom` / `top`.
    TopBottom,
    /// `type`: chest `left`/`right` or slab `bottom`/`top`.
    ChestType,
    /// Door `hinge` (`left` / `right`).
    Hinge,
    /// `vertical_direction` (`up` / `down`).
    VerticalDirection,
    /// A property whose *name* is a cardinal direction (`north=true`, ...).
    DirectionKey,
}

/// Which blocks a rule applies to. The first matching row wins, so block
/// specific rows must precede [`BlockMatch::Any`] rows.
#[derive(Clone, Copy, Debug)]
enum BlockMatch {
    Any,
    Suffix(&'static str),
    Exact(&'static [&'static str]),
}

impl BlockMatch {
    fn matches(self, local: &str) -> bool {
        match self {
            BlockMatch::Any => true,
            BlockMatch::Suffix(suffix) => local.ends_with(suffix),
            BlockMatch::Exact(names) => names.contains(&local),
        }
    }
}

struct PropertyRule {
    block: BlockMatch,
    property: &'static str,
    kind: RuleKind,
}

/// Blocks whose `facing` property only ever holds a horizontal direction.
const HORIZONTAL_FACING_BLOCKS: &[&str] = &[
    "chest",
    "trapped_chest",
    "ender_chest",
    "furnace",
    "blast_furnace",
    "smoker",
    "carved_pumpkin",
    "jack_o_lantern",
    "campfire",
    "soul_campfire",
    "bell",
    "comparator",
    "repeater",
    "lectern",
    "stonecutter",
    "loom",
    "beehive",
    "bee_nest",
    "decorated_pot",
    "cocoa",
    "end_portal_frame",
    "chiseled_bookshelf",
    "ladder",
    "grindstone",
    "vault",
    "calibrated_sculk_sensor",
    "structure_block",
    "big_dripleaf",
    "small_dripleaf",
    "pink_petals",
    "lever",
    "tripwire_hook",
];

/// Blocks with a rail `shape` property.
const RAIL_BLOCKS: &[&str] = &["rail", "powered_rail", "detector_rail", "activator_rail"];

/// The rule table. Specific block rows come first.
const RULES: &[PropertyRule] = &[
    // Shapes whose family depends on the block.
    PropertyRule {
        block: BlockMatch::Exact(RAIL_BLOCKS),
        property: "shape",
        kind: RuleKind::RailShape,
    },
    PropertyRule {
        block: BlockMatch::Suffix("_stairs"),
        property: "shape",
        kind: RuleKind::StairShape,
    },
    // Horizontal-only `facing`.
    PropertyRule {
        block: BlockMatch::Suffix("_stairs"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_door"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_trapdoor"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_fence_gate"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_bed"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_button"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_wall_sign"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_wall_hanging_sign"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_wall_banner"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_wall_skull"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_wall_head"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_wall_torch"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_wall_fan"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Suffix("_glazed_terracotta"),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    PropertyRule {
        block: BlockMatch::Exact(HORIZONTAL_FACING_BLOCKS),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::Horizontal),
    },
    // A hopper faces down or sideways, never up.
    PropertyRule {
        block: BlockMatch::Exact(&["hopper"]),
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::NoUp),
    },
    // Everything else with `facing` can point up or down.
    PropertyRule {
        block: BlockMatch::Any,
        property: "facing",
        kind: RuleKind::Direction(DirectionSpace::SixWay),
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "axis",
        kind: RuleKind::Axis,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "orientation",
        kind: RuleKind::Orientation,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "rotation",
        kind: RuleKind::RotationIndex,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "shape",
        kind: RuleKind::Shape,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "half",
        kind: RuleKind::TopBottom,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "type",
        kind: RuleKind::ChestType,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "hinge",
        kind: RuleKind::Hinge,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "vertical_direction",
        kind: RuleKind::VerticalDirection,
    },
    // Multi-face connections (`wall`, `fence`, `vine`, redstone wire, ...).
    PropertyRule {
        block: BlockMatch::Any,
        property: "north",
        kind: RuleKind::DirectionKey,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "south",
        kind: RuleKind::DirectionKey,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "east",
        kind: RuleKind::DirectionKey,
    },
    PropertyRule {
        block: BlockMatch::Any,
        property: "west",
        kind: RuleKind::DirectionKey,
    },
];

fn rule_for(local: &str, property: &str) -> Option<RuleKind> {
    RULES
        .iter()
        .find(|rule| rule.property == property && rule.block.matches(local))
        .map(|rule| rule.kind)
}

/// Guess a rule for an unknown (modded) property from its value. This keeps
/// direction-like modded properties rotating even when the block is unknown.
fn inferred_rule(value: &str) -> Option<RuleKind> {
    if direction_vector(value).is_some() {
        return Some(RuleKind::Direction(DirectionSpace::SixWay));
    }
    if axis_vector(value).is_some() {
        return Some(RuleKind::Axis);
    }
    if is_stairs_shape(value) {
        return Some(RuleKind::StairShape);
    }
    if is_rail_shape_value(value) {
        return Some(RuleKind::RailShape);
    }
    if let Some((first, second)) = value.split_once('_')
        && direction_vector(first).is_some()
        && direction_vector(second).is_some()
    {
        return Some(RuleKind::Orientation);
    }
    None
}

// ---------------------------------------------------------------------------
// Linear transforms
// ---------------------------------------------------------------------------

/// A signed axis permutation: how `(x, y, z)` maps through a rotation or
/// mirror. Minecraft uses +x east, +y up, +z south and right-handed rotations.
#[derive(Clone, Copy, Debug)]
struct LinearTransform {
    rows: [[i32; 3]; 3],
}

impl LinearTransform {
    const IDENTITY: Self = Self {
        rows: [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
    };

    fn apply(self, vector: IVec3) -> IVec3 {
        IVec3::new(
            self.rows[0][0] * vector.x + self.rows[0][1] * vector.y + self.rows[0][2] * vector.z,
            self.rows[1][0] * vector.x + self.rows[1][1] * vector.y + self.rows[1][2] * vector.z,
            self.rows[2][0] * vector.x + self.rows[2][1] * vector.y + self.rows[2][2] * vector.z,
        )
    }
}

/// `after` then `before`, i.e. the matrix product `before * after`.
fn multiply(before: LinearTransform, after: LinearTransform) -> LinearTransform {
    let mut rows = [[0; 3]; 3];
    for (row, out) in rows.iter_mut().enumerate() {
        for (column, value) in out.iter_mut().enumerate() {
            *value = (0..3)
                .map(|k| before.rows[row][k] * after.rows[k][column])
                .sum();
        }
    }
    LinearTransform { rows }
}

fn quarter_turn(axis: Axis) -> LinearTransform {
    let rows = match axis {
        Axis::Y => [[0, 0, -1], [0, 1, 0], [1, 0, 0]],
        Axis::X => [[1, 0, 0], [0, 0, -1], [0, 1, 0]],
        Axis::Z => [[0, -1, 0], [1, 0, 0], [0, 0, 1]],
    };
    LinearTransform { rows }
}

fn rotation_matrix(axis: Axis, steps: u8) -> LinearTransform {
    let mut matrix = LinearTransform::IDENTITY;
    let step = quarter_turn(axis);
    for _ in 0..(steps % 4) {
        matrix = multiply(step, matrix);
    }
    matrix
}

fn mirror_matrix(axis: FlipAxis) -> LinearTransform {
    let rows = match axis {
        FlipAxis::NorthSouth => [[-1, 0, 0], [0, 1, 0], [0, 0, 1]],
        FlipAxis::EastWest => [[1, 0, 0], [0, 1, 0], [0, 0, -1]],
        FlipAxis::UpDown => [[1, 0, 0], [0, -1, 0], [0, 0, 1]],
    };
    LinearTransform { rows }
}

#[derive(Clone, Copy, Debug)]
enum TransformKind {
    Rotate { axis: Axis, steps: u8 },
    Mirror(FlipAxis),
}

#[derive(Clone, Copy, Debug)]
struct StateTransformMatrix {
    kind: TransformKind,
    matrix: LinearTransform,
}

// ---------------------------------------------------------------------------
// Direction helpers
// ---------------------------------------------------------------------------

fn is_horizontal(value: &str) -> bool {
    matches!(value, "north" | "east" | "south" | "west")
}

fn direction_vector(value: &str) -> Option<IVec3> {
    Some(match value {
        "north" => IVec3::new(0, 0, -1),
        "south" => IVec3::new(0, 0, 1),
        "east" => IVec3::new(1, 0, 0),
        "west" => IVec3::new(-1, 0, 0),
        "up" => IVec3::new(0, 1, 0),
        "down" => IVec3::new(0, -1, 0),
        _ => return None,
    })
}

fn vector_direction(vector: IVec3) -> Option<&'static str> {
    Some(match (vector.x, vector.y, vector.z) {
        (0, 0, -1) => "north",
        (0, 0, 1) => "south",
        (1, 0, 0) => "east",
        (-1, 0, 0) => "west",
        (0, 1, 0) => "up",
        (0, -1, 0) => "down",
        _ => return None,
    })
}

fn axis_vector(value: &str) -> Option<IVec3> {
    Some(match value {
        "x" => IVec3::new(1, 0, 0),
        "y" => IVec3::new(0, 1, 0),
        "z" => IVec3::new(0, 0, 1),
        _ => return None,
    })
}

/// An axis ignores the sign, so a flipped direction still names the same axis.
fn vector_axis(vector: IVec3) -> Option<&'static str> {
    Some(match (vector.x.abs(), vector.y.abs(), vector.z.abs()) {
        (1, 0, 0) => "x",
        (0, 1, 0) => "y",
        (0, 0, 1) => "z",
        _ => return None,
    })
}

fn is_stairs_shape(value: &str) -> bool {
    matches!(
        value,
        "straight" | "inner_left" | "inner_right" | "outer_left" | "outer_right"
    )
}

fn is_rail_shape_value(value: &str) -> bool {
    if let Some(direction) = value.strip_prefix("ascending_") {
        return is_horizontal(direction);
    }
    let mut parts = value.split('_');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(first), Some(second), None) => is_horizontal(first) && is_horizontal(second),
        _ => false,
    }
}

fn direction_order(direction: &str) -> usize {
    match direction {
        "north" => 0,
        "south" => 1,
        "east" => 2,
        "west" => 3,
        _ => 4,
    }
}

fn canonical_pair(first: &str, second: &str) -> String {
    if direction_order(first) <= direction_order(second) {
        format!("{first}_{second}")
    } else {
        format!("{second}_{first}")
    }
}

// ---------------------------------------------------------------------------
// Property value transforms
// ---------------------------------------------------------------------------

fn transform_direction_value(
    value: &str,
    space: DirectionSpace,
    matrix: LinearTransform,
) -> String {
    let Some(vector) = direction_vector(value) else {
        return value.to_owned();
    };
    let Some(direction) = vector_direction(matrix.apply(vector)) else {
        return value.to_owned();
    };
    let allowed = match space {
        DirectionSpace::SixWay => true,
        DirectionSpace::Horizontal => is_horizontal(direction),
        DirectionSpace::NoUp => direction != "up",
    };
    if allowed {
        direction.to_owned()
    } else {
        // The property has no value for that direction (a stair cannot face
        // up, a hopper cannot face up); keep the original rather than invent
        // an invalid state.
        value.to_owned()
    }
}

fn transform_axis_value(value: &str, matrix: LinearTransform) -> String {
    let Some(vector) = axis_vector(value) else {
        return value.to_owned();
    };
    vector_axis(matrix.apply(vector))
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_owned())
}

fn transform_orientation_value(value: &str, matrix: LinearTransform) -> String {
    let Some((front, top)) = value.split_once('_') else {
        return value.to_owned();
    };
    let (Some(front_vector), Some(top_vector)) = (direction_vector(front), direction_vector(top))
    else {
        return value.to_owned();
    };
    let Some(new_front) = vector_direction(matrix.apply(front_vector)) else {
        return value.to_owned();
    };
    let mut new_top = vector_direction(matrix.apply(top_vector));
    // WorldEdit normalises an orientation whose top ended up pointing down
    // back to up; neither jigsaws nor crafters have a `*_down` orientation.
    if new_top == Some("down") {
        new_top = Some("up");
    }
    match new_top {
        Some(top) => format!("{new_front}_{top}"),
        None => value.to_owned(),
    }
}

fn transform_rotation_index(value: &str, kind: TransformKind) -> String {
    let Ok(index) = value.parse::<u8>() else {
        return value.to_owned();
    };
    if index >= 16 {
        return value.to_owned();
    }
    let index = match kind {
        // 0 = south, 4 = west, 8 = north, 12 = east: a clockwise quarter turn
        // adds four.
        TransformKind::Rotate {
            axis: Axis::Y,
            steps,
        } => (index + 4 * (steps % 4)) % 16,
        // Mirroring east/west swaps the two sides, keeping north and south.
        TransformKind::Mirror(FlipAxis::NorthSouth) => (16 - index) % 16,
        // Mirroring north/south maps south (0) to north (8).
        TransformKind::Mirror(FlipAxis::EastWest) => (8 + 16 - index) % 16,
        // A vertical mirror and a horizontal axis rotation leave the sign's
        // facing alone; WorldEdit does not model a vertical reflection for it.
        TransformKind::Mirror(FlipAxis::UpDown)
        | TransformKind::Rotate {
            axis: Axis::X | Axis::Z,
            ..
        } => index,
    };
    index.to_string()
}

fn transform_stair_shape(value: &str, kind: TransformKind) -> String {
    let mirrored = matches!(
        kind,
        TransformKind::Mirror(FlipAxis::NorthSouth | FlipAxis::EastWest)
    );
    if !mirrored {
        return value.to_owned();
    }
    match value {
        "inner_left" => "inner_right",
        "inner_right" => "inner_left",
        "outer_left" => "outer_right",
        "outer_right" => "outer_left",
        other => other,
    }
    .to_owned()
}

fn transform_rail_shape(value: &str, transform: StateTransformMatrix) -> String {
    if let TransformKind::Mirror(FlipAxis::UpDown) = transform.kind {
        // A vertical mirror reverses an ascending rail's slope.
        return match value {
            "ascending_east" => "ascending_west",
            "ascending_west" => "ascending_east",
            "ascending_north" => "ascending_south",
            "ascending_south" => "ascending_north",
            other => other,
        }
        .to_owned();
    }
    if let Some(direction) = value.strip_prefix("ascending_") {
        let Some(direction) = direction_vector(direction) else {
            return value.to_owned();
        };
        return match vector_direction(transform.matrix.apply(direction)) {
            Some(direction) if is_horizontal(direction) => format!("ascending_{direction}"),
            _ => value.to_owned(),
        };
    }
    let parts: Vec<&str> = value.split('_').collect();
    if parts.len() != 2 {
        return value.to_owned();
    }
    let (Some(first), Some(second)) = (direction_vector(parts[0]), direction_vector(parts[1]))
    else {
        return value.to_owned();
    };
    let (Some(first), Some(second)) = (
        vector_direction(transform.matrix.apply(first)),
        vector_direction(transform.matrix.apply(second)),
    ) else {
        return value.to_owned();
    };
    if is_horizontal(first) && is_horizontal(second) {
        canonical_pair(first, second)
    } else {
        value.to_owned()
    }
}

fn transform_shape(value: &str, transform: StateTransformMatrix) -> String {
    if is_stairs_shape(value) {
        transform_stair_shape(value, transform.kind)
    } else if is_rail_shape_value(value) {
        transform_rail_shape(value, transform)
    } else {
        value.to_owned()
    }
}

fn transform_top_bottom(value: &str, kind: TransformKind) -> String {
    if !matches!(kind, TransformKind::Mirror(FlipAxis::UpDown)) {
        return value.to_owned();
    }
    match value {
        "bottom" => "top",
        "top" => "bottom",
        other => other,
    }
    .to_owned()
}

fn transform_chest_type(value: &str, kind: TransformKind) -> String {
    match kind {
        TransformKind::Mirror(FlipAxis::NorthSouth | FlipAxis::EastWest) => match value {
            "left" => "right",
            "right" => "left",
            other => other,
        }
        .to_owned(),
        TransformKind::Mirror(FlipAxis::UpDown) => transform_top_bottom(value, kind),
        _ => value.to_owned(),
    }
}

fn transform_hinge(value: &str, kind: TransformKind) -> String {
    if !matches!(
        kind,
        TransformKind::Mirror(FlipAxis::NorthSouth | FlipAxis::EastWest)
    ) {
        return value.to_owned();
    }
    match value {
        "left" => "right",
        "right" => "left",
        other => other,
    }
    .to_owned()
}

fn transform_vertical_direction(value: &str, kind: TransformKind) -> String {
    if !matches!(kind, TransformKind::Mirror(FlipAxis::UpDown)) {
        return value.to_owned();
    }
    match value {
        "up" => "down",
        "down" => "up",
        other => other,
    }
    .to_owned()
}

fn transform_value(kind: RuleKind, value: &str, transform: StateTransformMatrix) -> String {
    match kind {
        RuleKind::Direction(space) => transform_direction_value(value, space, transform.matrix),
        RuleKind::Axis => transform_axis_value(value, transform.matrix),
        RuleKind::Orientation => transform_orientation_value(value, transform.matrix),
        RuleKind::RotationIndex => transform_rotation_index(value, transform.kind),
        RuleKind::Shape => transform_shape(value, transform),
        RuleKind::StairShape => transform_stair_shape(value, transform.kind),
        RuleKind::RailShape => transform_rail_shape(value, transform),
        RuleKind::TopBottom => transform_top_bottom(value, transform.kind),
        RuleKind::ChestType => transform_chest_type(value, transform.kind),
        RuleKind::Hinge => transform_hinge(value, transform.kind),
        RuleKind::VerticalDirection => transform_vertical_direction(value, transform.kind),
        RuleKind::DirectionKey => value.to_owned(),
    }
}

fn transform_direction_key(key: &str, matrix: LinearTransform) -> String {
    let Some(vector) = direction_vector(key) else {
        return key.to_owned();
    };
    match vector_direction(matrix.apply(vector)) {
        Some(direction) if is_horizontal(direction) => direction.to_owned(),
        // A vertical result has no cardinal key to move to. Keep the original
        // instead of dropping the connection under an X/Z rotation.
        _ => key.to_owned(),
    }
}

fn transform_state(state: &ParsedState, transform: StateTransformMatrix) -> ParsedState {
    let local = local_name(&state.name);
    let mut properties = BTreeMap::new();
    for (key, value) in &state.properties {
        match rule_for(local, key).or_else(|| inferred_rule(value)) {
            Some(RuleKind::DirectionKey) => {
                let new_key = transform_direction_key(key, transform.matrix);
                properties.insert(new_key, value.clone());
            }
            Some(kind) => {
                properties.insert(key.clone(), transform_value(kind, value, transform));
            }
            None => {
                properties.insert(key.clone(), value.clone());
            }
        }
    }
    ParsedState {
        name: state.name.clone(),
        properties,
    }
}

/// Quarter-turn count for a rotation.
///
/// Computed from [`Rotation::degrees`] directly: [`Rotation::steps`] casts the
/// degree value through `u8`, which truncates 270 to 14 and reports 0 steps.
fn rotation_steps(rotation: Rotation) -> u8 {
    (rotation.degrees().rem_euclid(360) / 90) as u8
}

/// Rotate every orientation-carrying property of a block state around the
/// vertical (Y) axis. This is the historical `//rotate` transform.
pub fn rotate_state(state: &ParsedState, rotation: Rotation) -> ParsedState {
    let steps = rotation_steps(rotation) % 4;
    if steps == 0 {
        return state.clone();
    }
    transform_state(
        state,
        StateTransformMatrix {
            kind: TransformKind::Rotate {
                axis: Axis::Y,
                steps,
            },
            matrix: rotation_matrix(Axis::Y, steps),
        },
    )
}

/// Mirror a block state across the requested plane.
pub fn flip_state(state: &ParsedState, axis: FlipAxis) -> ParsedState {
    transform_state(
        state,
        StateTransformMatrix {
            kind: TransformKind::Mirror(axis),
            matrix: mirror_matrix(axis),
        },
    )
}

// ---------------------------------------------------------------------------
// 3D rotations
// ---------------------------------------------------------------------------
//
// Sunrise uses Minecraft's coordinate convention: +x east, +y up, +z south.
// Rotations are right-handed about the positive axis:
//
//   Y 90: (x, y, z) -> (-z, y, x)   (north -> east, the //rotate direction)
//   X 90: (x, y, z) -> (x, -z, y)   (up -> south, north -> up)
//   Z 90: (x, y, z) -> (-y, x, z)   (up -> west, north -> north)
//
// `Rotation3` applies Y, then X, then Z.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    X,
    Y,
    Z,
}

fn rotate_vec3(mut vector: IVec3, axis: Axis, steps: u8) -> IVec3 {
    for _ in 0..steps % 4 {
        vector = match axis {
            Axis::Y => IVec3::new(-vector.z, vector.y, vector.x),
            Axis::X => IVec3::new(vector.x, -vector.z, vector.y),
            Axis::Z => IVec3::new(-vector.y, vector.x, vector.z),
        };
    }
    vector
}

fn rotate_about_horizontal_axis(state: &ParsedState, axis: Axis, steps: u8) -> ParsedState {
    let steps = steps % 4;
    if steps == 0 {
        return state.clone();
    }
    transform_state(
        state,
        StateTransformMatrix {
            kind: TransformKind::Rotate { axis, steps },
            matrix: rotation_matrix(axis, steps),
        },
    )
}

/// Apply a 3D rotation: Y, then X, then Z, each a quarter-turn multiple.
///
/// The horizontal axes use Minecraft's right-handed vector convention (+x
/// east, +y up, +z south), documented above [`rotate_vec3`]. Stair `shape`
/// and sign `rotation` are best-effort under X/Z as noted on
/// [`rotate_about_horizontal_axis`].
pub fn rotate3_state(state: &ParsedState, rotation: Rotation3) -> ParsedState {
    let mut result = rotate_state(state, rotation.y);
    result = rotate_about_horizontal_axis(&result, Axis::X, rotation_steps(rotation.x));
    result = rotate_about_horizontal_axis(&result, Axis::Z, rotation_steps(rotation.z));
    result
}

fn transform_palette(module: &mut ModularBlock, transform: impl Fn(&ParsedState) -> ParsedState) {
    for entry in &mut module.palette {
        if let Ok(state) = parse_block_state(entry) {
            *entry = transform(&state).canonical();
        }
    }
}

fn index_in(size: IVec3, pos: IVec3) -> Option<usize> {
    if pos.x < 0 || pos.y < 0 || pos.z < 0 || pos.x >= size.x || pos.y >= size.y || pos.z >= size.z
    {
        return None;
    }
    Some(((pos.y as usize * size.z as usize) + pos.z as usize) * size.x as usize + pos.x as usize)
}

fn set_nbt_position(nbt: &mut Nbt, pos: IVec3) {
    if let Nbt::Compound(compound) = nbt {
        compound.insert("x".into(), Nbt::Int(pos.x));
        compound.insert("y".into(), Nbt::Int(pos.y));
        compound.insert("z".into(), Nbt::Int(pos.z));
    }
}

fn apply_flip(module: &mut ModularBlock, axis: FlipAxis) -> Result<()> {
    let size = module.size;
    let old_blocks = module.blocks.clone();
    let mut new_blocks = vec![0u16; old_blocks.len()];
    for (index, palette_index) in old_blocks.iter().enumerate() {
        let pos = module
            .position_of(index)
            .ok_or(WorldEditError::OutOfBounds(IVec3::splat(index as i32)))?;
        let new_pos = match axis {
            FlipAxis::NorthSouth => IVec3::new(size.x - 1 - pos.x, pos.y, pos.z),
            FlipAxis::EastWest => IVec3::new(pos.x, pos.y, size.z - 1 - pos.z),
            FlipAxis::UpDown => IVec3::new(pos.x, size.y - 1 - pos.y, pos.z),
        };
        let new_index = index_in(size, new_pos).ok_or(WorldEditError::OutOfBounds(new_pos))?;
        new_blocks[new_index] = *palette_index;
    }
    module.blocks = new_blocks;
    transform_palette(module, |state| flip_state(state, axis));
    for (pos, nbt) in &mut module.block_entities {
        *pos = match axis {
            FlipAxis::NorthSouth => IVec3::new(size.x - 1 - pos.x, pos.y, pos.z),
            FlipAxis::EastWest => IVec3::new(pos.x, pos.y, size.z - 1 - pos.z),
            FlipAxis::UpDown => IVec3::new(pos.x, size.y - 1 - pos.y, pos.z),
        };
        set_nbt_position(nbt, *pos);
    }
    Ok(())
}

fn apply_rotation(module: &mut ModularBlock, rotation: Rotation) -> Result<()> {
    let steps = rotation_steps(rotation) % 4;
    if steps == 0 {
        return Ok(());
    }

    let old_size = module.size;
    let old_blocks = module.blocks.clone();
    let new_size = match steps {
        1 | 3 => IVec3::new(old_size.z, old_size.y, old_size.x),
        _ => old_size,
    };
    let cells = new_size.x as usize * new_size.y as usize * new_size.z as usize;
    let mut new_blocks = vec![0u16; cells];

    for (index, palette_index) in old_blocks.iter().enumerate() {
        let pos = module
            .position_of(index)
            .ok_or(WorldEditError::OutOfBounds(IVec3::splat(index as i32)))?;
        let new_pos = match steps {
            1 => IVec3::new(old_size.z - 1 - pos.z, pos.y, pos.x),
            2 => IVec3::new(old_size.x - 1 - pos.x, pos.y, old_size.z - 1 - pos.z),
            3 => IVec3::new(pos.z, pos.y, old_size.x - 1 - pos.x),
            _ => pos,
        };
        let new_index = index_in(new_size, new_pos).ok_or(WorldEditError::OutOfBounds(new_pos))?;
        new_blocks[new_index] = *palette_index;
    }

    module.size = new_size;
    module.blocks = new_blocks;
    transform_palette(module, |state| rotate_state(state, rotation));
    for (pos, nbt) in &mut module.block_entities {
        let new_pos = match steps {
            1 => IVec3::new(old_size.z - 1 - pos.z, pos.y, pos.x),
            2 => IVec3::new(old_size.x - 1 - pos.x, pos.y, old_size.z - 1 - pos.z),
            3 => IVec3::new(pos.z, pos.y, old_size.x - 1 - pos.x),
            _ => *pos,
        };
        *pos = new_pos;
        set_nbt_position(nbt, *pos);
    }
    Ok(())
}

/// Apply a flip and then a rotation to a modular structure in place.
pub fn transform_module(module: &mut ModularBlock, transform: StateTransform) -> Result<()> {
    if let Some(axis) = transform.flip {
        apply_flip(module, axis)?;
    }
    apply_rotation(module, transform.rotation)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Origin-relative module transforms
// ---------------------------------------------------------------------------

/// Rebuild a module's cells after `transform_position` is applied to every
/// world-relative coordinate `pivot_offset + cell`.
///
/// The returned value is the transformed minimum, i.e. the new pivot offset.
fn rebuild_module_about(
    module: &mut ModularBlock,
    pivot_offset: IVec3,
    transform_position: impl Fn(IVec3) -> IVec3,
) -> Result<IVec3> {
    let old_blocks = module.blocks.clone();
    let mut transformed = Vec::with_capacity(old_blocks.len());
    let mut min = IVec3::splat(i32::MAX);
    let mut max = IVec3::splat(i32::MIN);

    for index in 0..old_blocks.len() {
        let pos = module
            .position_of(index)
            .ok_or(WorldEditError::OutOfBounds(IVec3::splat(index as i32)))?;
        let moved = transform_position(pivot_offset + pos);
        min = min.min(moved);
        max = max.max(moved);
        transformed.push(moved);
    }

    let new_size = (max - min + IVec3::ONE).max(IVec3::ONE);
    let cells = new_size.x as usize * new_size.y as usize * new_size.z as usize;
    let mut new_blocks = vec![0u16; cells];
    for (index, palette_index) in old_blocks.iter().enumerate() {
        let local = transformed[index] - min;
        let new_index = index_in(new_size, local).ok_or(WorldEditError::OutOfBounds(local))?;
        new_blocks[new_index] = *palette_index;
    }

    module.size = new_size;
    module.blocks = new_blocks;

    let old_entities = std::mem::take(&mut module.block_entities);
    let mut new_entities = Vec::with_capacity(old_entities.len());
    for (pos, mut nbt) in old_entities {
        let local = transform_position(pivot_offset + pos) - min;
        set_nbt_position(&mut nbt, local);
        new_entities.push((local, nbt));
    }
    module.block_entities = new_entities;

    Ok(min)
}

/// Rotate a module about the clipboard origin, treating `pivot_offset` as the
/// world offset of cell `(0, 0, 0)` relative to that origin.
///
/// Returns the new pivot offset (the transformed minimum) so callers can keep
/// pasting relative to the same world anchor. Palette order and indices are
/// preserved; cell coordinates, block-entity positions and their `x`/`y`/`z`
/// NBT fields are transformed with the same Y → X → Z rotation as
/// [`rotate3_state`].
pub fn rotate_module_about(
    module: &mut ModularBlock,
    pivot_offset: IVec3,
    rotation: Rotation3,
) -> Result<IVec3> {
    let steps_y = rotation_steps(rotation.y);
    let steps_x = rotation_steps(rotation.x);
    let steps_z = rotation_steps(rotation.z);
    let new_min = rebuild_module_about(module, pivot_offset, |position| {
        let position = rotate_vec3(position, Axis::Y, steps_y);
        let position = rotate_vec3(position, Axis::X, steps_x);
        rotate_vec3(position, Axis::Z, steps_z)
    })?;
    transform_palette(module, |state| rotate3_state(state, rotation));
    Ok(new_min)
}

/// Mirror a module about the clipboard origin, treating `pivot_offset` as the
/// world offset of cell `(0, 0, 0)` relative to that origin.
///
/// Returns the new pivot offset. Palette order and indices are preserved;
/// cell coordinates, block-entity positions and their `x`/`y`/`z` NBT fields
/// are mirrored with [`flip_state`].
pub fn flip_module_about(
    module: &mut ModularBlock,
    pivot_offset: IVec3,
    axis: FlipAxis,
) -> Result<IVec3> {
    let new_min = rebuild_module_about(module, pivot_offset, |position| match axis {
        FlipAxis::NorthSouth => IVec3::new(-position.x, position.y, position.z),
        FlipAxis::EastWest => IVec3::new(position.x, position.y, -position.z),
        FlipAxis::UpDown => IVec3::new(position.x, -position.y, position.z),
    })?;
    transform_palette(module, |state| flip_state(state, axis));
    Ok(new_min)
}
