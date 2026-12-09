//! Entity clipboard model.
//!
//! A copied selection stores entities as [`EntityClipboardEntry`] values: the
//! full entity NBT plus a block position relative to the clipboard origin.
//! Positions are floored into block space on capture, which is also the rule
//! the world adapter uses to decide whether an entity is inside a selection.
//!
//! Riders are not stored as separate entries. Save data nests a rider in its
//! vehicle's `Passengers` list, so spawning the vehicle re-creates the whole
//! stack; storing the rider twice would spawn a duplicate. The rule is
//! therefore **nested passenger wins**: an entity whose UUID appears anywhere
//! in another entity's `Passengers` tree is dropped from the flat entry list,
//! and the tree itself is preserved.
//!
//! Paste planning strips identity recursively (`UUID`, `UUIDMost`,
//! `UUIDLeast`) so the host generates a fresh entity identity, rewrites `Pos`
//! and keeps every other tag, including unknown modded data.

use std::collections::HashSet;

use glam::{IVec3, Vec3};

use crate::error::{Result, WorldEditError};
use crate::types::{EntitySnapshot, FlipAxis, Nbt, Rotation, Rotation3};

/// One copied entity.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityClipboardEntry {
    /// Block position relative to the clipboard origin (floored at capture).
    pub relative: IVec3,
    /// Full entity tag and source position.
    pub snapshot: EntitySnapshot,
}

/// A captured set of entities, positioned relative to a clipboard origin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntityClipboard {
    pub entries: Vec<EntityClipboardEntry>,
    /// The selection minimum (or placement anchor) the offsets are relative to.
    pub origin: IVec3,
    /// Relative lower bound of the entries, after any transform.
    pub min: IVec3,
    /// Relative upper bound of the entries, after any transform.
    pub max: IVec3,
}

/// Entities ready to be handed to `WorldEditWorld::spawn_entity`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PastePlan {
    /// Spawn snapshots with fresh identity and translated positions.
    pub entities: Vec<EntitySnapshot>,
    /// Entries dropped because they were riders or duplicate roots.
    pub skipped: usize,
}

impl PastePlan {
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }
}

/// A named mirror direction for [`EntityClipboard::flip_direction`].
///
/// The six names map to the three [`FlipAxis`] mirrors: north/south mirror the
/// east/west axis (`NorthSouth`), east/west mirror the north/south axis
/// (`EastWest`), and up/down mirror the vertical axis (`UpDown`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FlipDirection {
    North,
    South,
    East,
    West,
    Up,
    Down,
}

impl FlipDirection {
    fn axis(self) -> FlipAxis {
        match self {
            Self::North | Self::South => FlipAxis::NorthSouth,
            Self::East | Self::West => FlipAxis::EastWest,
            Self::Up | Self::Down => FlipAxis::UpDown,
        }
    }
}

impl EntityClipboard {
    /// Capture entities relative to `origin` (normally the selection minimum).
    ///
    /// Snapshots without an NBT `id`, players, riders nested in another
    /// snapshot's `Passengers` tree and duplicate roots are dropped. The
    /// stored snapshots always have `id = None`; the source id belongs to
    /// history, not to the clipboard. When `max_entities` is set, more kept
    /// entries than the limit fail with [`WorldEditError::LimitExceeded`].
    pub fn capture<I>(entities: I, origin: IVec3, max_entities: Option<u32>) -> Result<Self>
    where
        I: IntoIterator<Item = EntitySnapshot>,
    {
        let raw: Vec<EntitySnapshot> = entities.into_iter().collect();

        let mut nested = HashSet::new();
        for snapshot in &raw {
            collect_passenger_uuids(&snapshot.nbt, &mut nested);
        }

        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for mut snapshot in raw {
            let Some(kind) = entity_kind(&snapshot.nbt) else {
                continue;
            };
            if is_player_kind(&kind) {
                continue;
            }
            if let Some(uuid) = entity_uuid(&snapshot.nbt)
                && (nested.contains(&uuid) || !seen.insert(uuid))
            {
                continue;
            }
            snapshot.id = None;
            let relative = floor_position(snapshot.pos) - origin;
            entries.push(EntityClipboardEntry { relative, snapshot });
        }

        check_limit(entries.len(), max_entities)?;

        let mut clipboard = Self {
            entries,
            origin,
            min: IVec3::ZERO,
            max: IVec3::ZERO,
        };
        clipboard.recompute_bounds();
        Ok(clipboard)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Size of the relative bounds, or zero for an empty clipboard.
    pub fn size(&self) -> IVec3 {
        if self.entries.is_empty() {
            IVec3::ZERO
        } else {
            self.max - self.min + IVec3::ONE
        }
    }

    /// Relative lower and upper bounds of the stored entries.
    pub fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    /// World block position of `entry` when the clipboard origin is placed at
    /// `target`.
    pub fn target_position(&self, target: IVec3, entry: &EntityClipboardEntry) -> IVec3 {
        target + entry.relative
    }

    /// Build spawn snapshots for a paste whose origin lands at `target`.
    ///
    /// Riders are dropped again defensively (a caller may have built the
    /// clipboard by hand), UUID keys are removed from the root and every
    /// passenger, and `Pos` is rewritten to `target + relative`.
    pub fn plan_paste(&self, target: IVec3, max_entities: Option<u32>) -> Result<PastePlan> {
        let mut nested = HashSet::new();
        for entry in &self.entries {
            collect_passenger_uuids(&entry.snapshot.nbt, &mut nested);
        }

        let mut seen = HashSet::new();
        let mut entities = Vec::new();
        let mut skipped = 0usize;
        for entry in &self.entries {
            if let Some(uuid) = entity_uuid(&entry.snapshot.nbt)
                && (nested.contains(&uuid) || !seen.insert(uuid))
            {
                skipped += 1;
                continue;
            }

            let mut snapshot = entry.snapshot.clone();
            snapshot.id = None;
            snapshot.pos = target.as_vec3() + entry.relative.as_vec3();
            set_pos(&mut snapshot.nbt, snapshot.pos);
            strip_uuids(&mut snapshot.nbt);
            entities.push(snapshot);
        }

        check_limit(entities.len(), max_entities)?;
        Ok(PastePlan { entities, skipped })
    }

    /// Rotate every entry around the clipboard origin, Y then X then Z.
    ///
    /// Positions, `Rotation` (yaw/pitch) and `Facing` (string or item-frame
    /// byte) are transformed recursively through `Passengers`. Other NBT is
    /// left untouched.
    pub fn rotate(&mut self, rotation: Rotation3) {
        for entry in &mut self.entries {
            entry.relative = rotate_ivec3(entry.relative, rotation);
            transform_rotation_nbt(&mut entry.snapshot.nbt, rotation);
            transform_facing_rotation_nbt(&mut entry.snapshot.nbt, rotation);
        }
        self.recompute_bounds();
    }

    /// Rotate a quarter turn around Y.
    pub fn rotate_y(&mut self, rotation: Rotation) {
        self.rotate(Rotation3::y(rotation));
    }

    /// Mirror every entry around the clipboard origin.
    pub fn flip(&mut self, axis: FlipAxis) {
        for entry in &mut self.entries {
            entry.relative = flip_ivec3(entry.relative, axis);
            transform_facing_nbt(&mut entry.snapshot.nbt, axis);
        }
        self.recompute_bounds();
    }

    /// Mirror towards one of the six named directions.
    pub fn flip_direction(&mut self, direction: FlipDirection) {
        self.flip(direction.axis());
    }

    fn recompute_bounds(&mut self) {
        if self.entries.is_empty() {
            self.min = IVec3::ZERO;
            self.max = IVec3::ZERO;
            return;
        }
        let mut min = IVec3::splat(i32::MAX);
        let mut max = IVec3::splat(i32::MIN);
        for entry in &self.entries {
            min = min.min(entry.relative);
            max = max.max(entry.relative);
        }
        self.min = min;
        self.max = max;
    }
}

fn check_limit(count: usize, max_entities: Option<u32>) -> Result<()> {
    if let Some(limit) = max_entities
        && count > limit as usize
    {
        return Err(WorldEditError::LimitExceeded {
            volume: count as u64,
            limit: u64::from(limit),
        });
    }
    Ok(())
}

fn floor_position(pos: Vec3) -> IVec3 {
    IVec3::new(
        pos.x.floor() as i32,
        pos.y.floor() as i32,
        pos.z.floor() as i32,
    )
}

/// The NBT `id` of an entity, if it is a string.
pub fn entity_kind(nbt: &Nbt) -> Option<String> {
    match nbt.get("id") {
        Some(Nbt::String(value)) => Some(value.to_string_lossy()),
        _ => None,
    }
}

fn is_player_kind(kind: &str) -> bool {
    kind == "minecraft:player" || kind == "player" || kind.ends_with(":player")
}

/// The `UUID` int array of an entity, if present and well formed.
pub fn entity_uuid(nbt: &Nbt) -> Option<[i32; 4]> {
    match nbt.get("UUID") {
        Some(Nbt::IntArray(values)) if values.len() == 4 => {
            Some([values[0], values[1], values[2], values[3]])
        }
        _ => None,
    }
}

/// Remove `UUID`, `UUIDMost` and `UUIDLeast` from a tag and every descendant.
/// Returns the number of keys removed.
pub fn strip_uuids(nbt: &mut Nbt) -> usize {
    let mut removed = 0;
    strip_uuids_in(nbt, &mut removed);
    removed
}

fn strip_uuids_in(nbt: &mut Nbt, removed: &mut usize) {
    match nbt {
        Nbt::Compound(map) => {
            for key in ["UUID", "UUIDMost", "UUIDLeast"] {
                if map.remove(&key.into()).is_some() {
                    *removed += 1;
                }
            }
            map.for_each_mut(|_, value| strip_uuids_in(value, removed));
        }
        Nbt::List(values) => {
            for value in values {
                strip_uuids_in(value, removed);
            }
        }
        _ => {}
    }
}

/// Write an entity `Pos` list (three doubles).
pub fn set_pos(nbt: &mut Nbt, pos: Vec3) {
    if let Nbt::Compound(map) = nbt {
        map.insert(
            "Pos".into(),
            Nbt::List(vec![
                Nbt::Double(f64::from(pos.x).to_bits()),
                Nbt::Double(f64::from(pos.y).to_bits()),
                Nbt::Double(f64::from(pos.z).to_bits()),
            ]),
        );
    }
}

/// Apply a quarter-turn rotation to an entity's `Rotation` list (and every
/// nested passenger's), leaving all other tags untouched.
pub fn rotate_rotation(nbt: &mut Nbt, rotation: Rotation3) {
    transform_rotation_nbt(nbt, rotation);
}

/// Write yaw/pitch into an existing `Rotation` list as vanilla floats.
pub fn set_rotation(nbt: &mut Nbt, yaw: f32, pitch: f32) {
    if let Some(Nbt::List(values)) = nbt.get_mut("Rotation") {
        if values.len() < 2 {
            values.resize(2, Nbt::Float(0.0f32.to_bits()));
        }
        values[0] = Nbt::Float(yaw.to_bits());
        values[1] = Nbt::Float(pitch.to_bits());
    }
}

/// Collect the UUIDs of every entity nested under `Passengers`.
pub fn passenger_uuids(nbt: &Nbt) -> Vec<[i32; 4]> {
    let mut uuids = HashSet::new();
    collect_passenger_uuids(nbt, &mut uuids);
    let mut uuids: Vec<_> = uuids.into_iter().collect();
    uuids.sort_unstable();
    uuids
}

fn collect_passenger_uuids(nbt: &Nbt, uuids: &mut HashSet<[i32; 4]>) {
    let Some(Nbt::List(passengers)) = nbt.get("Passengers") else {
        return;
    };
    for passenger in passengers {
        if let Some(uuid) = entity_uuid(passenger) {
            uuids.insert(uuid);
        }
        collect_passenger_uuids(passenger, uuids);
    }
}

fn transform_rotation_nbt(nbt: &mut Nbt, rotation: Rotation3) {
    if rotation.is_identity() {
        return;
    }
    if let Some(value) = nbt.get_mut("Rotation") {
        transform_rotation_value(value, rotation);
    }
    if let Some(Nbt::List(passengers)) = nbt.get_mut("Passengers") {
        for passenger in passengers {
            transform_rotation_nbt(passenger, rotation);
        }
    }
}

fn transform_rotation_value(value: &mut Nbt, rotation: Rotation3) {
    let Nbt::List(values) = value else {
        return;
    };
    if values.len() < 2 {
        return;
    }
    let (Some(yaw), Some(pitch)) = (numeric_f32(&values[0]), numeric_f32(&values[1])) else {
        return;
    };
    let (yaw, pitch) = rotate_angles(yaw, pitch, rotation);
    values[0] = Nbt::Float(yaw.to_bits());
    values[1] = Nbt::Float(pitch.to_bits());
}

fn transform_facing_nbt(nbt: &mut Nbt, axis: FlipAxis) {
    if let Some(value) = nbt.get_mut("Facing")
        && let Some(transformed) = flip_facing_value(value, axis)
    {
        *value = transformed;
    }
    if let Some(Nbt::List(passengers)) = nbt.get_mut("Passengers") {
        for passenger in passengers {
            transform_facing_nbt(passenger, axis);
        }
    }
}

fn transform_facing_rotation_nbt(nbt: &mut Nbt, rotation: Rotation3) {
    if let Some(value) = nbt.get_mut("Facing")
        && let Some(transformed) = rotate_facing_value(value, rotation)
    {
        *value = transformed;
    }
    if let Some(Nbt::List(passengers)) = nbt.get_mut("Passengers") {
        for passenger in passengers {
            transform_facing_rotation_nbt(passenger, rotation);
        }
    }
}

fn rotate_facing_value(value: &Nbt, rotation: Rotation3) -> Option<Nbt> {
    match value {
        Nbt::String(name) => {
            let direction = direction_from_name(&name.to_string_lossy())?;
            let rotated = rotate_ivec3(direction, rotation);
            Some(Nbt::String(name_from_direction(rotated)?.into()))
        }
        Nbt::Byte(code) => {
            let direction = direction_from_byte(*code)?;
            let rotated = rotate_ivec3(direction, rotation);
            Some(Nbt::Byte(byte_from_direction(rotated)?))
        }
        _ => None,
    }
}

fn flip_facing_value(value: &Nbt, axis: FlipAxis) -> Option<Nbt> {
    match value {
        Nbt::String(name) => {
            let direction = direction_from_name(&name.to_string_lossy())?;
            let flipped = flip_ivec3(direction, axis);
            Some(Nbt::String(name_from_direction(flipped)?.into()))
        }
        Nbt::Byte(code) => {
            let direction = direction_from_byte(*code)?;
            let flipped = flip_ivec3(direction, axis);
            Some(Nbt::Byte(byte_from_direction(flipped)?))
        }
        _ => None,
    }
}

fn numeric_f32(value: &Nbt) -> Option<f32> {
    Some(match value {
        Nbt::Float(bits) => f32::from_bits(*bits),
        Nbt::Double(bits) => f64::from_bits(*bits) as f32,
        Nbt::Byte(value) => f32::from(*value),
        Nbt::Short(value) => f32::from(*value),
        Nbt::Int(value) => *value as f32,
        Nbt::Long(value) => *value as f32,
        _ => return None,
    })
}

fn rotate_ivec3(mut vector: IVec3, rotation: Rotation3) -> IVec3 {
    for _ in 0..rotation.y.steps() {
        vector = IVec3::new(-vector.z, vector.y, vector.x);
    }
    for _ in 0..rotation.x.steps() {
        vector = IVec3::new(vector.x, -vector.z, vector.y);
    }
    for _ in 0..rotation.z.steps() {
        vector = IVec3::new(-vector.y, vector.x, vector.z);
    }
    vector
}

fn flip_ivec3(vector: IVec3, axis: FlipAxis) -> IVec3 {
    match axis {
        FlipAxis::NorthSouth => IVec3::new(-vector.x, vector.y, vector.z),
        FlipAxis::EastWest => IVec3::new(vector.x, vector.y, -vector.z),
        FlipAxis::UpDown => IVec3::new(vector.x, -vector.y, vector.z),
    }
}

fn rotate_angles(yaw: f32, pitch: f32, rotation: Rotation3) -> (f32, f32) {
    if rotation.x == Rotation::None && rotation.z == Rotation::None {
        let yaw = (yaw + 90.0 * f32::from(rotation.y.steps())).rem_euclid(360.0);
        return (yaw, pitch);
    }

    let direction = rotate_f64(look_direction(yaw, pitch), rotation);
    look_angles(direction)
}

fn look_direction(yaw: f32, pitch: f32) -> [f64; 3] {
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ]
}

fn look_angles(direction: [f64; 3]) -> (f32, f32) {
    let [x, y, z] = direction;
    let yaw = ((-x).atan2(z).to_degrees() as f32).rem_euclid(360.0);
    let pitch = (-y).asin().to_degrees() as f32;
    (yaw, pitch)
}

fn rotate_f64(mut vector: [f64; 3], rotation: Rotation3) -> [f64; 3] {
    for _ in 0..rotation.y.steps() {
        vector = [-vector[2], vector[1], vector[0]];
    }
    for _ in 0..rotation.x.steps() {
        vector = [vector[0], -vector[2], vector[1]];
    }
    for _ in 0..rotation.z.steps() {
        vector = [-vector[1], vector[0], vector[2]];
    }
    vector
}

fn direction_from_name(value: &str) -> Option<IVec3> {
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

fn name_from_direction(vector: IVec3) -> Option<&'static str> {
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

/// Vanilla item-frame `Facing` byte: 0 down, 1 up, 2 north, 3 south, 4 west,
/// 5 east.
fn direction_from_byte(code: i8) -> Option<IVec3> {
    Some(match code {
        0 => IVec3::new(0, -1, 0),
        1 => IVec3::new(0, 1, 0),
        2 => IVec3::new(0, 0, -1),
        3 => IVec3::new(0, 0, 1),
        4 => IVec3::new(-1, 0, 0),
        5 => IVec3::new(1, 0, 0),
        _ => return None,
    })
}

fn byte_from_direction(vector: IVec3) -> Option<i8> {
    Some(match (vector.x, vector.y, vector.z) {
        (0, -1, 0) => 0,
        (0, 1, 0) => 1,
        (0, 0, -1) => 2,
        (0, 0, 1) => 3,
        (-1, 0, 0) => 4,
        (1, 0, 0) => 5,
        _ => return None,
    })
}
