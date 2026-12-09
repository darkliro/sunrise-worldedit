//! Public data contract of `sunrise-worldedit`.
//!
//! These types are deliberately independent from protocol block-state ids: every
//! block state travels as its canonical textual form (`minecraft:oak_stairs[facing=north]`),
//! so modules, clipboards and undo records stay valid across registry reloads and
//! across Minecraft versions that reshuffle numeric ids.

use std::collections::{BTreeMap, HashMap};

use glam::{IVec3, Vec3};
use serde::{Deserialize, Serialize};

/// NBT as Sunrise's faithful Java Edition tag tree.
pub type Nbt = sunrise_core::nbt::Tag;

/// A dimension / level identifier (`minecraft:overworld`, `mymod:arena`).
pub type WorldId = String;

/// The shape of a selection. Only the cuboid form changes all region
/// operations; the other shapes filter `iter`/`contains` so `//set`,
/// `//replace`, `//copy` and `//cut` work on them too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionShape {
    #[default]
    Cuboid,
    Sphere,
    Cylinder,
}

/// One axis-aligned block selection.
///
/// `pos1` and `pos2` are stored exactly as the player clicked them; [`Self::min`]
/// and [`Self::max`] give the normalized inclusive bounds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuboidSelection {
    pub world_id: WorldId,
    pub pos1: IVec3,
    pub pos2: IVec3,
    #[serde(default)]
    pub shape: SelectionShape,
}

impl CuboidSelection {
    pub fn new(world_id: impl Into<WorldId>, pos1: IVec3, pos2: IVec3) -> Self {
        Self {
            world_id: world_id.into(),
            pos1,
            pos2,
            shape: SelectionShape::Cuboid,
        }
    }

    pub fn with_shape(mut self, shape: SelectionShape) -> Self {
        self.shape = shape;
        self
    }

    /// Inclusive lower corner on every axis.
    pub fn min(&self) -> IVec3 {
        self.pos1.min(self.pos2)
    }

    /// Inclusive upper corner on every axis.
    pub fn max(&self) -> IVec3 {
        self.pos1.max(self.pos2)
    }

    /// Size on every axis (at least one block).
    pub fn size(&self) -> IVec3 {
        (self.max() - self.min() + IVec3::ONE).max(IVec3::ONE)
    }

    /// Number of blocks in the selection (shape-aware).
    pub fn volume(&self) -> u64 {
        match self.shape {
            SelectionShape::Cuboid => {
                let size = self.size();
                size.x as u64 * size.y as u64 * size.z as u64
            }
            _ => self.iter().count() as u64,
        }
    }

    pub fn contains(&self, pos: IVec3) -> bool {
        let (min, max) = (self.min(), self.max());
        pos.x >= min.x
            && pos.x <= max.x
            && pos.y >= min.y
            && pos.y <= max.y
            && pos.z >= min.z
            && pos.z <= max.z
            && shape_contains(self.shape, min, max, pos)
    }

    /// Every coordinate of the selection, x fastest, then z, then y.
    pub fn iter(&self) -> impl Iterator<Item = IVec3> + '_ {
        let (min, max) = (self.min(), self.max());
        let shape = self.shape;
        (min.y..=max.y)
            .flat_map(move |y| {
                (min.z..=max.z).flat_map(move |z| (min.x..=max.x).map(move |x| IVec3::new(x, y, z)))
            })
            .filter(move |pos| shape_contains(shape, min, max, *pos))
    }

    /// The selection with `pos1`/`pos2` normalized.
    pub fn normalized(&self) -> Self {
        Self {
            world_id: self.world_id.clone(),
            pos1: self.min(),
            pos2: self.max(),
            shape: self.shape,
        }
    }

    /// Grow or shrink the selection on each axis by `amount` (negative contracts),
    /// clamped so the selection never becomes empty.
    pub fn expand(&mut self, amount: IVec3) {
        let min = self.min() - amount;
        let max = self.max() + amount;
        let min = min.min(max);
        let max = max.max(min);
        self.pos1 = min;
        self.pos2 = max;
    }

    /// Shrink the selection on each axis by `amount` (negative expands).
    pub fn contract(&mut self, amount: IVec3) {
        self.expand(-amount);
    }
}

fn shape_contains(shape: SelectionShape, min: IVec3, max: IVec3, pos: IVec3) -> bool {
    match shape {
        SelectionShape::Cuboid => true,
        SelectionShape::Sphere | SelectionShape::Cylinder => {
            let size = (max - min + IVec3::ONE).max(IVec3::ONE);
            let center = min.as_vec3() + (size - IVec3::ONE).as_vec3() / 2.0;
            let point = pos.as_vec3();
            let delta = point - center;
            let (diameter, radial) = if shape == SelectionShape::Cylinder {
                // A cylinder's radius comes from its horizontal axes; height
                // does not shrink the disc.
                (
                    size.x.min(size.z) as f32,
                    (delta.x * delta.x + delta.z * delta.z).sqrt(),
                )
            } else {
                (size.as_vec3().min_element(), delta.length())
            };
            let radius = (diameter - 1.0).max(0.0) / 2.0 + 0.5;
            radial <= radius + 1e-6
        }
    }
}

/// A canonical block state: registry name plus sorted textual properties.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ParsedState {
    pub name: String,
    pub properties: BTreeMap<String, String>,
}

impl ParsedState {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            properties: BTreeMap::new(),
        }
    }

    pub fn with(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.properties.insert(key.into(), value.into());
        self
    }

    /// The canonical textual form: `minecraft:oak_stairs[facing=north,half=bottom]`.
    pub fn canonical(&self) -> String {
        if self.properties.is_empty() {
            return self.name.clone();
        }
        let mut out = String::with_capacity(self.name.len() + 16);
        out.push_str(&self.name);
        out.push('[');
        for (i, (key, value)) in self.properties.iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            out.push_str(key);
            out.push('=');
            out.push_str(value);
        }
        out.push(']');
        out
    }

    /// Whether this state is `minecraft:air`, `cave_air` or `void_air`.
    pub fn is_air(&self) -> bool {
        matches!(
            self.name.as_str(),
            "air"
                | "cave_air"
                | "void_air"
                | "minecraft:air"
                | "minecraft:cave_air"
                | "minecraft:void_air"
        )
    }
}

impl std::fmt::Display for ParsedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.canonical())
    }
}

/// One weighted alternative of a [`BlockPattern`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightedState {
    pub state: ParsedState,
    pub weight: u32,
}

/// A weighted block pattern (`stone`, `oak_stairs[facing=north]`,
/// `70%stone,30%cobblestone`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockPattern {
    pub entries: Vec<WeightedState>,
}

impl BlockPattern {
    /// Total weight of every alternative.
    pub fn total_weight(&self) -> u32 {
        self.entries.iter().map(|e| e.weight).sum()
    }

    /// Deterministically pick the alternative containing `roll` in `[0, total_weight)`.
    pub fn pick_roll(&self, roll: u32) -> Option<&ParsedState> {
        let total = self.total_weight();
        if total == 0 {
            return None;
        }
        let mut roll = roll % total;
        for entry in &self.entries {
            if roll < entry.weight {
                return Some(&entry.state);
            }
            roll -= entry.weight;
        }
        self.entries.last().map(|e| &e.state)
    }

    /// Pick with a caller supplied random source.
    pub fn pick(&self, mut random: impl FnMut(u32) -> u32) -> Option<&ParsedState> {
        self.pick_roll(random(self.total_weight().max(1)))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One accepted term of a [`BlockMask`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskTerm {
    /// Matches one exact state (properties not listed are ignored).
    State(ParsedState),
    /// Matches a block tag such as `#minecraft:logs`.
    Tag(String),
    /// Matches every air variant.
    Air,
    /// Matches every state except air variants.
    NotAir,
    /// Matches anything.
    Any,
}

/// A boolean mask expression.
///
/// The `terms` field on [`BlockMask`] keeps the old comma-only form working;
/// when `expr` is present it is the authoritative expression.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskExpr {
    Term(MaskTerm),
    Not(Box<MaskExpr>),
    And(Box<MaskExpr>, Box<MaskExpr>),
    Or(Box<MaskExpr>, Box<MaskExpr>),
    Xor(Box<MaskExpr>, Box<MaskExpr>),
    /// Matches the given percentage of positions; `roll` is `0..100`.
    Chance(u8, Box<MaskExpr>),
    /// Every non-air state (`#existing`).
    Existing,
    /// A solid block (`#solid`).
    Solid,
    /// A liquid block (`#liquid`).
    Liquid,
    /// An opaque block (`#opaque`).
    Opaque,
    /// Matches everything (`*`).
    Any,
}

/// Facts a mask needs from the platform that owns the block registry.
///
/// Defaults are deliberately conservative: unknown tags do not match, while
/// `#solid`, `#liquid` and `#opaque` fall back to the small built-in tables.
pub trait MaskContext {
    fn has_tag(&self, _state: &ParsedState, _tag: &str) -> bool {
        false
    }

    fn is_solid(&self, _state: &ParsedState) -> Option<bool> {
        None
    }

    fn is_liquid(&self, _state: &ParsedState) -> Option<bool> {
        None
    }

    fn is_opaque(&self, _state: &ParsedState) -> Option<bool> {
        None
    }
}

/// Built-in tag/fact tables, used when no platform context is available.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinMaskContext;

impl MaskContext for BuiltinMaskContext {
    fn has_tag(&self, state: &ParsedState, tag: &str) -> bool {
        crate::pattern::builtin_tag_matches(tag, &state.name)
    }

    fn is_solid(&self, state: &ParsedState) -> Option<bool> {
        Some(!state.is_air())
    }
}

/// A block mask (`stone`, `#logs`, `!air`, `stone,dirt`, `!air&!water`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockMask {
    /// Top-level comma-separated terms, retained for simple masks and callers.
    pub terms: Vec<MaskTerm>,
    /// Full boolean expression; `None` means the OR of `terms`.
    pub expr: Option<MaskExpr>,
}

impl BlockMask {
    pub fn simple(terms: Vec<MaskTerm>) -> Self {
        Self { terms, expr: None }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.expr.is_none()
    }

    /// Evaluate with a platform context and a deterministic `0..100` roll.
    pub fn matches(&self, state: &ParsedState, context: &dyn MaskContext, roll: u8) -> bool {
        match &self.expr {
            Some(expr) => mask_expr_matches(expr, state, context, roll),
            None => self
                .terms
                .iter()
                .any(|term| term_matches(term, state, context, roll)),
        }
    }
}

fn term_matches(
    term: &MaskTerm,
    state: &ParsedState,
    context: &dyn MaskContext,
    _roll: u8,
) -> bool {
    match term {
        MaskTerm::State(term) => {
            term.name == state.name
                && term
                    .properties
                    .iter()
                    .all(|(key, value)| state.properties.get(key) == Some(value))
        }
        MaskTerm::Tag(tag) => context.has_tag(state, tag),
        MaskTerm::Air => state.is_air(),
        MaskTerm::NotAir => !state.is_air(),
        MaskTerm::Any => true,
    }
}

fn mask_expr_matches(
    expr: &MaskExpr,
    state: &ParsedState,
    context: &dyn MaskContext,
    roll: u8,
) -> bool {
    match expr {
        MaskExpr::Term(term) => term_matches(term, state, context, roll),
        MaskExpr::Not(inner) => !mask_expr_matches(inner, state, context, roll),
        MaskExpr::And(left, right) => {
            mask_expr_matches(left, state, context, roll)
                && mask_expr_matches(right, state, context, roll)
        }
        MaskExpr::Or(left, right) => {
            mask_expr_matches(left, state, context, roll)
                || mask_expr_matches(right, state, context, roll)
        }
        MaskExpr::Xor(left, right) => {
            mask_expr_matches(left, state, context, roll)
                ^ mask_expr_matches(right, state, context, roll)
        }
        MaskExpr::Chance(percent, inner) => {
            roll < *percent && mask_expr_matches(inner, state, context, roll)
        }
        MaskExpr::Existing => !state.is_air(),
        MaskExpr::Solid => context.is_solid(state).unwrap_or(!state.is_air()),
        MaskExpr::Liquid => context.is_liquid(state).unwrap_or(false),
        MaskExpr::Opaque => context.is_opaque(state).unwrap_or(!state.is_air()),
        MaskExpr::Any => true,
    }
}

/// Quarter-turn rotation used by `//rotate` and clipboard transforms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Rotation {
    #[default]
    None,
    Clockwise90,
    Clockwise180,
    Clockwise270,
}

impl Rotation {
    pub fn from_degrees(degrees: i32) -> Option<Self> {
        match degrees.rem_euclid(360) {
            0 => Some(Self::None),
            90 => Some(Self::Clockwise90),
            180 => Some(Self::Clockwise180),
            270 => Some(Self::Clockwise270),
            _ => None,
        }
    }

    pub fn degrees(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Clockwise90 => 90,
            Self::Clockwise180 => 180,
            Self::Clockwise270 => 270,
        }
    }

    pub fn steps(self) -> u8 {
        (self.degrees() / 90) as u8
    }
}

/// A rotation around the three axes, applied in Y → X → Z order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rotation3 {
    pub y: Rotation,
    pub x: Rotation,
    pub z: Rotation,
}

impl Rotation3 {
    pub fn y(y: Rotation) -> Self {
        Self {
            y,
            ..Self::default()
        }
    }

    pub fn new(y: Rotation, x: Rotation, z: Rotation) -> Self {
        Self { y, x, z }
    }

    pub fn from_degrees(y: i32, x: i32, z: i32) -> Option<Self> {
        Some(Self {
            y: Rotation::from_degrees(y)?,
            x: Rotation::from_degrees(x)?,
            z: Rotation::from_degrees(z)?,
        })
    }

    pub fn is_identity(self) -> bool {
        self.y == Rotation::None && self.x == Rotation::None && self.z == Rotation::None
    }
}

/// The mirror used by `//flip`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FlipAxis {
    /// East and west swap (the default WorldEdit flip).
    #[default]
    NorthSouth,
    /// North and south swap.
    EastWest,
    /// Up and down swap.
    UpDown,
}

/// A rotation and optional mirror applied to clipboard states and coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateTransform {
    pub rotation: Rotation,
    pub flip: Option<FlipAxis>,
}

impl StateTransform {
    pub fn rotated(rotation: Rotation) -> Self {
        Self {
            rotation,
            flip: None,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.rotation == Rotation::None && self.flip.is_none()
    }
}

/// One saved block state plus its block-entity NBT, if any.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredBlock {
    pub state: String,
    pub nbt: Option<Nbt>,
}

/// One reversible block mutation.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockChange {
    pub pos: IVec3,
    pub before: Option<StoredBlock>,
    pub after: Option<StoredBlock>,
}

/// Which extra data a copy or cut captures beside blocks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopyOptions {
    pub entities: bool,
    pub biomes: bool,
}

/// A group of changes recorded as one undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub label: String,
    pub world_id: WorldId,
    pub changes: Vec<BlockChange>,
    pub entities: Vec<EntityChange>,
    pub biomes: Vec<crate::model::biome::BiomeChange>,
}

impl HistoryEntry {
    pub fn len(&self) -> usize {
        self.changes.len() + self.entities.len() + self.biomes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.entities.is_empty() && self.biomes.is_empty()
    }
}

/// One entity mutation a job applied, replayed by undo/redo.
#[derive(Clone, Debug, PartialEq)]
pub enum EntityChange {
    Removed {
        id: EntityId,
        snapshot: EntitySnapshot,
    },
    Spawned {
        id: EntityId,
        snapshot: EntitySnapshot,
    },
}

/// Direction of a history replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryDirection {
    Undo,
    Redo,
}

/// Per-session undo/redo stacks.
#[derive(Clone, Debug)]
pub struct EditHistory {
    pub undo: Vec<HistoryEntry>,
    pub redo: Vec<HistoryEntry>,
    pub limit: usize,
}

impl Default for EditHistory {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: 64,
        }
    }
}

impl EditHistory {
    pub fn with_limit(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    pub fn record(&mut self, entry: HistoryEntry) {
        if entry.is_empty() {
            return;
        }
        self.undo.push(entry);
        while self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn pop_undo(&mut self) -> Option<HistoryEntry> {
        self.undo.pop()
    }

    pub fn pop_redo(&mut self) -> Option<HistoryEntry> {
        self.redo.pop()
    }

    pub fn push_redo(&mut self, entry: HistoryEntry) {
        self.redo.push(entry);
        while self.redo.len() > self.limit {
            self.redo.remove(0);
        }
    }

    pub fn push_undo(&mut self, entry: HistoryEntry) {
        self.undo.push(entry);
        while self.undo.len() > self.limit {
            self.undo.remove(0);
        }
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}

/// A palette-indexed, anchor-relative structure.
///
/// The anchor is implicitly `(0, 0, 0)`: every stored coordinate is relative to
/// it. `blocks` is a dense x-fastest, then z, then y array of indices into
/// `palette`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModularBlock {
    pub name: String,
    pub size: IVec3,
    pub palette: Vec<String>,
    pub blocks: Vec<u16>,
    pub block_entities: Vec<(IVec3, Nbt)>,
    pub tags: BTreeMap<String, String>,
}

impl ModularBlock {
    /// An air-filled structure of `size` blocks.
    pub fn new(name: impl Into<String>, size: IVec3) -> Self {
        let size = size.max(IVec3::ONE);
        let cells = (size.x as usize) * (size.y as usize) * (size.z as usize);
        Self {
            name: name.into(),
            size,
            palette: vec!["minecraft:air".to_owned()],
            blocks: vec![0; cells],
            block_entities: Vec::new(),
            tags: BTreeMap::new(),
        }
    }

    pub fn cell_count(&self) -> usize {
        self.blocks.len()
    }

    /// Index of a relative block position, if it is inside the structure.
    pub fn index(&self, pos: IVec3) -> Option<usize> {
        if pos.x < 0
            || pos.y < 0
            || pos.z < 0
            || pos.x >= self.size.x
            || pos.y >= self.size.y
            || pos.z >= self.size.z
        {
            return None;
        }
        Some(
            ((pos.y as usize * self.size.z as usize) + pos.z as usize) * self.size.x as usize
                + pos.x as usize,
        )
    }

    /// Position of a dense index.
    pub fn position_of(&self, index: usize) -> Option<IVec3> {
        if index >= self.blocks.len() {
            return None;
        }
        let x = index % self.size.x as usize;
        let rest = index / self.size.x as usize;
        let z = rest % self.size.z as usize;
        let y = rest / self.size.z as usize;
        Some(IVec3::new(x as i32, y as i32, z as i32))
    }

    pub fn palette_index(&self, pos: IVec3) -> Option<u16> {
        self.index(pos).map(|i| self.blocks[i])
    }

    pub fn state_at(&self, pos: IVec3) -> Option<&str> {
        let index = self.palette_index(pos)? as usize;
        self.palette.get(index).map(String::as_str)
    }

    /// Insert `state` in the palette if absent and return its index.
    pub fn intern(&mut self, state: &str) -> crate::error::Result<u16> {
        if let Some(index) = self.palette.iter().position(|entry| entry == state) {
            return Ok(index as u16);
        }
        if self.palette.len() >= u16::MAX as usize {
            return Err(crate::error::WorldEditError::PaletteFull);
        }
        self.palette.push(state.to_owned());
        Ok((self.palette.len() - 1) as u16)
    }

    pub fn set_state(&mut self, pos: IVec3, state: &str) -> crate::error::Result<()> {
        let index = self
            .index(pos)
            .ok_or(crate::error::WorldEditError::OutOfBounds(pos))?;
        let palette_index = self.intern(state)?;
        self.blocks[index] = palette_index;
        Ok(())
    }

    pub fn set_palette_index(&mut self, pos: IVec3, index: u16) -> crate::error::Result<()> {
        let cell = self
            .index(pos)
            .ok_or(crate::error::WorldEditError::OutOfBounds(pos))?;
        if index as usize >= self.palette.len() {
            return Err(crate::error::WorldEditError::InvalidPaletteIndex(index));
        }
        self.blocks[cell] = index;
        Ok(())
    }

    pub fn set_block_entity(&mut self, pos: IVec3, nbt: Nbt) {
        if let Some(entry) = self.block_entities.iter_mut().find(|(p, _)| *p == pos) {
            entry.1 = nbt;
        } else {
            self.block_entities.push((pos, nbt));
        }
    }

    pub fn block_entity_at(&self, pos: IVec3) -> Option<&Nbt> {
        self.block_entities
            .iter()
            .find(|(p, _)| *p == pos)
            .map(|(_, nbt)| nbt)
    }

    /// Drop a block entity (used when its block no longer carries one).
    pub fn remove_block_entity(&mut self, pos: IVec3) -> Option<Nbt> {
        let index = self.block_entities.iter().position(|(p, _)| *p == pos)?;
        Some(self.block_entities.remove(index).1)
    }

    /// Transform positions, states and block-entity coordinates in place.
    pub fn transform(&mut self, transform: StateTransform) -> crate::error::Result<()> {
        crate::pattern::transform_module(self, transform)
    }
}

/// A copied selection positioned in the world.
#[derive(Clone, Debug, PartialEq)]
pub struct Clipboard {
    pub block: ModularBlock,
    /// The player's placement position when the clipboard was copied.
    /// WorldEdit pastes relative to this point.
    pub origin: IVec3,
    /// The world minimum of the copied region. A clipboard cell `r` was at
    /// `source_min + r` before any transform.
    pub source_min: IVec3,
    pub world_id: WorldId,
    /// The source selection, when the clipboard came from one.
    pub selection: Option<CuboidSelection>,
    pub transform: StateTransform,
    /// Entities captured with the selection, anchored at [`Self::origin`].
    pub entities: crate::model::entity::EntityClipboard,
    /// The biome lattice captured with the selection, when `-b` was used.
    pub biomes: Option<BiomeClipboard>,
}

impl Clipboard {
    pub fn new(block: ModularBlock, origin: IVec3, world_id: impl Into<WorldId>) -> Self {
        Self {
            source_min: origin,
            block,
            origin,
            world_id: world_id.into(),
            selection: None,
            transform: StateTransform::default(),
            entities: crate::model::entity::EntityClipboard::default(),
            biomes: None,
        }
    }

    pub fn with_source_min(
        block: ModularBlock,
        origin: IVec3,
        source_min: IVec3,
        world_id: impl Into<WorldId>,
    ) -> Self {
        Self {
            block,
            origin,
            source_min,
            world_id: world_id.into(),
            selection: None,
            transform: StateTransform::default(),
            entities: crate::model::entity::EntityClipboard::default(),
            biomes: None,
        }
    }

    /// Offset applied to every relative cell for a paste at `destination`.
    pub fn placement_offset(&self, destination: IVec3) -> IVec3 {
        destination - self.origin + self.source_min
    }

    /// Where relative cell `relative` lands for a paste at `destination`.
    pub fn target_position(&self, destination: IVec3, relative: IVec3) -> IVec3 {
        self.placement_offset(destination) + relative
    }

    /// The clipboard with its anchor shifted so the structure's bottom centre
    /// sits under `centre`.
    pub fn centered_at(&self, centre: IVec3) -> IVec3 {
        let size = self.block.size;
        IVec3::new(centre.x - size.x / 2, centre.y, centre.z - size.z / 2)
    }
}

/// Options shared by every paste-like operation.
#[derive(Clone, Debug, PartialEq)]
pub struct PasteOptions {
    /// Skip air cells from the clipboard (WorldEdit's `-a`).
    pub ignore_air: bool,
    /// Paste back at the original coordinates (WorldEdit's `-o`).
    pub at_origin: bool,
    /// Select the pasted region afterwards (WorldEdit's `-s`).
    pub select_after: bool,
    /// Compute the selection but do not write blocks (WorldEdit's `-n`).
    pub preview: bool,
    /// Only paste cells matching this source mask (WorldEdit's `-m`).
    pub source_mask: Option<BlockMask>,
    /// Skip structure-void blocks (WorldEdit's `-v`).
    pub skip_structure_void: bool,
    /// Paste stored entities (WorldEdit's `-e`).
    pub entities: bool,
    /// Paste stored biomes (WorldEdit's `-b`).
    pub biomes: bool,
}

impl Default for PasteOptions {
    fn default() -> Self {
        Self {
            ignore_air: false,
            at_origin: false,
            select_after: false,
            preview: false,
            source_mask: None,
            skip_structure_void: true,
            entities: false,
            biomes: false,
        }
    }
}

/// Where relative commands anchor when no explicit position is given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlacementMode {
    #[default]
    Player,
    Pos1,
}

/// Block-application ordering used during large edits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReorderMode {
    #[default]
    MultiStage,
    Fast,
    None,
}

/// Active super-pickaxe mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SuperPickaxeMode {
    #[default]
    Single,
    Area {
        range: u32,
    },
    Recursive {
        range: u32,
    },
}

/// Per-player super-pickaxe toggle and mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuperPickaxeState {
    pub enabled: bool,
    pub mode: SuperPickaxeMode,
}

/// A tool bound to an item id via `/tool`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolBinding {
    pub kind: String,
    pub args: Vec<String>,
}

/// Entity-category flags for `/butcher`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButcherFlags {
    pub all: bool,
    pub animals: bool,
    pub ambient: bool,
    pub friendly: bool,
    pub golems: bool,
    pub npcs: bool,
    pub pets: bool,
    pub water: bool,
    pub lightning: bool,
}

/// Per-player session preferences and tool state.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSession {
    pub gmask: Option<BlockMask>,
    pub fast_mode: bool,
    pub placement_mode: PlacementMode,
    pub reorder_mode: ReorderMode,
    pub timeout_ms: Option<u64>,
    pub superpickaxe: SuperPickaxeState,
    pub selected_snapshot: Option<String>,
    pub tool_bindings: HashMap<String, ToolBinding>,
    pub tracemask: Option<BlockMask>,
    pub edit_wand_enabled: bool,
    pub draw_selection: bool,
}

impl Default for PlayerSession {
    fn default() -> Self {
        Self {
            gmask: None,
            fast_mode: false,
            placement_mode: PlacementMode::Player,
            reorder_mode: ReorderMode::MultiStage,
            timeout_ms: None,
            superpickaxe: SuperPickaxeState::default(),
            selected_snapshot: None,
            tool_bindings: HashMap::new(),
            tracemask: None,
            edit_wand_enabled: true,
            draw_selection: true,
        }
    }
}

/// Per-player edit selection, clipboard, history and session state keyed by a stable player id.
#[derive(Default)]
pub struct SessionStore {
    pub selections: HashMap<String, CuboidSelection>,
    /// The shape new selections get, set by `//sel` before the corners exist.
    pub shapes: HashMap<String, SelectionShape>,
    pub clipboards: HashMap<String, Clipboard>,
    pub histories: HashMap<String, EditHistory>,
    pub players: HashMap<String, PlayerSession>,
}

impl SessionStore {
    pub fn selection(&self, player: &str) -> Option<&CuboidSelection> {
        self.selections.get(player)
    }

    pub fn shape(&self, player: &str) -> SelectionShape {
        self.shapes
            .get(player)
            .copied()
            .unwrap_or(SelectionShape::Cuboid)
    }

    pub fn set_shape(&mut self, player: &str, shape: SelectionShape) {
        self.shapes.insert(player.to_owned(), shape);
        if let Some(selection) = self.selections.get_mut(player) {
            selection.shape = shape;
        }
    }

    pub fn clipboard(&self, player: &str) -> Option<&Clipboard> {
        self.clipboards.get(player)
    }

    pub fn history_mut(&mut self, player: &str) -> &mut EditHistory {
        self.histories.entry(player.to_owned()).or_default()
    }

    pub fn player(&self, player: &str) -> Option<&PlayerSession> {
        self.players.get(player)
    }

    pub fn player_mut(&mut self, player: &str) -> &mut PlayerSession {
        self.players.entry(player.to_owned()).or_default()
    }

    pub fn remove_player(&mut self, player: &str) {
        self.selections.remove(player);
        self.shapes.remove(player);
        self.clipboards.remove(player);
        self.histories.remove(player);
        self.players.remove(player);
    }
}

/// A server entity id, stable only for the lifetime of an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EntityId(pub u64);

/// An entity captured for clipboard/history purposes.
///
/// `nbt` is the full entity tag (including `Pos`, `Rotation`, `UUID` and any
/// type-specific data); `pos` is the world position kept separately so the
/// engine can transform it without parsing the tag.
#[derive(Clone, Debug, PartialEq)]
pub struct EntitySnapshot {
    pub id: Option<EntityId>,
    pub pos: Vec3,
    pub nbt: Nbt,
}

/// A registry biome identifier (`minecraft:plains`, `mymod:void`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BiomeId(pub String);

impl BiomeId {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A copied biome lattice: every cell of the copied region at block
/// resolution, stored in a [`crate::model::biome::BiomeGrid`].
pub type BiomeClipboard = crate::model::biome::BiomeGrid;

/// A player position and look direction used by navigation and placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerPose {
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
}
