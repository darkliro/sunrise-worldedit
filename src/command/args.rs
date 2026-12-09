//! Coordinate, direction, amount and pattern argument helpers shared by the
//! command families.

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::pattern::parse_pattern;
use crate::types::{BlockPattern, CuboidSelection, ParsedState, SelectionShape, WeightedState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AxisDirection {
    North,
    South,
    East,
    West,
    Up,
    Down,
}

impl AxisDirection {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "north" => Some(Self::North),
            "south" => Some(Self::South),
            "east" => Some(Self::East),
            "west" => Some(Self::West),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }

    pub(crate) fn vector(self) -> IVec3 {
        match self {
            Self::North => IVec3::new(0, 0, -1),
            Self::South => IVec3::new(0, 0, 1),
            Self::East => IVec3::new(1, 0, 0),
            Self::West => IVec3::new(-1, 0, 0),
            Self::Up => IVec3::new(0, 1, 0),
            Self::Down => IVec3::new(0, -1, 0),
        }
    }
}

/// The horizontal direction closest to a yaw (`0` south, `90` west, `180`
/// north, `270` east).
pub(crate) fn nearest_facing(yaw: f32) -> AxisDirection {
    let yaw = yaw.rem_euclid(360.0);
    if yaw < 45.0 || yaw >= 315.0 {
        AxisDirection::South
    } else if yaw < 135.0 {
        AxisDirection::West
    } else if yaw < 225.0 {
        AxisDirection::North
    } else {
        AxisDirection::East
    }
}

pub(crate) fn parse_direction(raw: &str) -> Result<AxisDirection> {
    AxisDirection::parse(raw)
        .ok_or_else(|| WorldEditError::Usage(format!("unknown direction '{raw}'")))
}

pub(crate) fn parse_hollow_args(args: &[String]) -> Result<(i32, Option<BlockPattern>)> {
    let usage = "//hollow [thickness] [pattern]";
    let mut thickness = 1;
    let mut index = 0;
    if let Some(raw) = args.first()
        && let Ok(value) = raw.parse::<i32>()
    {
        if value < 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        }
        thickness = value;
        index = 1;
    }
    let pattern = match args.get(index) {
        Some(raw) => Some(parse_pattern(raw)?),
        None => None,
    };
    if args.len() > index + 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok((thickness, pattern))
}

pub(crate) fn air_pattern() -> BlockPattern {
    BlockPattern {
        entries: vec![WeightedState {
            state: ParsedState::new("minecraft:air"),
            weight: 1,
        }],
    }
}

pub(crate) fn pattern_argument(args: &[String], usage: &str) -> Result<BlockPattern> {
    let raw = args
        .first()
        .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
    parse_pattern(raw)
}

pub(crate) enum ExpandTarget {
    Amount(i32, Option<AxisDirection>),
    Vert,
}

pub(crate) fn expand_selection(
    selection: &mut CuboidSelection,
    amount: i32,
    direction: Option<AxisDirection>,
) {
    let amount = amount.max(0);
    let (mut min, mut max) = (selection.min(), selection.max());
    match direction {
        None => {
            let delta = IVec3::splat(amount);
            min -= delta;
            max += delta;
        }
        Some(AxisDirection::North) => min.z -= amount,
        Some(AxisDirection::South) => max.z += amount,
        Some(AxisDirection::East) => max.x += amount,
        Some(AxisDirection::West) => min.x -= amount,
        Some(AxisDirection::Up) => max.y += amount,
        Some(AxisDirection::Down) => min.y -= amount,
    }
    selection.pos1 = min;
    selection.pos2 = max;
}

pub(crate) fn contract_selection(
    selection: &mut CuboidSelection,
    amount: i32,
    direction: Option<AxisDirection>,
) {
    let amount = amount.max(0);
    let (mut min, mut max) = (selection.min(), selection.max());
    match direction {
        None => {
            let size = max - min + IVec3::ONE;
            let limit = (size - IVec3::ONE) / IVec3::splat(2);
            let shrink = IVec3::splat(amount).min(limit).max(IVec3::ZERO);
            min += shrink;
            max -= shrink;
        }
        Some(AxisDirection::North) => min.z = (min.z + amount).min(max.z),
        Some(AxisDirection::South) => max.z = (max.z - amount).max(min.z),
        Some(AxisDirection::East) => max.x = (max.x - amount).max(min.x),
        Some(AxisDirection::West) => min.x = (min.x + amount).min(max.x),
        Some(AxisDirection::Up) => max.y = (max.y - amount).max(min.y),
        Some(AxisDirection::Down) => min.y = (min.y + amount).min(max.y),
    }
    selection.pos1 = min;
    selection.pos2 = max;
}

pub(crate) fn parse_expand(
    args: &[String],
    default_amount: i32,
    command: &str,
) -> Result<ExpandTarget> {
    if args.len() > 2 {
        return Err(WorldEditError::Usage(format!(
            "{command} <amount> [direction]"
        )));
    }
    if args.is_empty() {
        return Ok(ExpandTarget::Amount(default_amount.max(0), None));
    }
    if args[0].eq_ignore_ascii_case("vert") {
        return Ok(ExpandTarget::Vert);
    }
    let amount = parse_i32(&args[0], &format!("{command} <amount> [direction]"))?;
    if amount < 0 {
        return Err(WorldEditError::Usage(format!(
            "{command} <amount> [direction]"
        )));
    }
    let direction = match args.get(1) {
        Some(value) => Some(parse_direction(value)?),
        None => None,
    };
    Ok(ExpandTarget::Amount(amount, direction))
}

pub(crate) fn parse_position(args: &[String]) -> Result<IVec3> {
    let parts = split_commas(args);
    if parts.len() != 3 {
        return Err(WorldEditError::Usage("coordinates x y z".to_owned()));
    }
    Ok(IVec3::new(
        parse_i32(parts[0], "coordinates x y z")?,
        parse_i32(parts[1], "coordinates x y z")?,
        parse_i32(parts[2], "coordinates x y z")?,
    ))
}

pub(crate) fn parse_size(args: &[String]) -> Result<IVec3> {
    if args.is_empty() {
        return Ok(IVec3::splat(16));
    }
    let parts = split_commas(args);
    if parts.len() != 3 {
        return Err(WorldEditError::Usage(
            "/module new <name> [sx sy sz]".to_owned(),
        ));
    }
    Ok(IVec3::new(
        parse_i32(parts[0], "module size x y z")?,
        parse_i32(parts[1], "module size x y z")?,
        parse_i32(parts[2], "module size x y z")?,
    ))
}

/// Flatten `x,y,z` and `x y z` argument styles into separate coordinates.
fn split_commas(args: &[String]) -> Vec<&str> {
    args.iter()
        .flat_map(|arg| arg.split(','))
        .filter(|part| !part.is_empty())
        .collect()
}

pub(crate) fn parse_count(args: &[String], command: &str) -> Result<usize> {
    match args.first() {
        None => Ok(1),
        Some(raw) => {
            let count = raw
                .parse::<usize>()
                .map_err(|_| WorldEditError::Usage(format!("{command} [n]")))?;
            Ok(count.clamp(1, 64))
        }
    }
}

pub(crate) fn parse_i32(value: &str, usage: &str) -> Result<i32> {
    value
        .parse::<i32>()
        .map_err(|_| WorldEditError::Usage(usage.to_owned()))
}

/// Reject commands that only make sense for a full cuboid selection.
pub(crate) fn require_cuboid(selection: &CuboidSelection, command: &str) -> Result<()> {
    if selection.shape == SelectionShape::Cuboid {
        return Ok(());
    }
    Err(WorldEditError::Usage(format!(
        "{command} needs a cuboid selection (current selection is {:?})",
        selection.shape
    )))
}

/// Split a command line, honouring single and double quotes.
pub fn tokenize(input: &str) -> Result<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut started = false;
    for ch in input.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => {
                quote = Some(ch);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, c) => {
                current.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err(WorldEditError::Usage("unterminated quote".to_owned()));
    }
    if started || !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}
