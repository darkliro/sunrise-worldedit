//! Selection shapes for WorldEdit selectors.
//!
//! This module replaces the `SelectionShape` special-casing in
//! [`crate::types`] with a small trait plus concrete implementations. It is
//! deliberately independent from the command layer so the command registry can
//! adopt it at its own pace; [`RegionKind::from_selection`] is the compatibility
//! bridge for the existing [`CuboidSelection`].
//!
//! All regions are *block regions*: [`Region::volume`] counts integer block
//! positions, and [`Region::iter`] walks those positions in the same
//! deterministic order as `CuboidSelection::iter` (x fastest, then z, then y).
//! Bounds are inclusive and normalized (`min <= max` on every axis) by every
//! constructor.
//!
//! # Extend semantics
//!
//! WorldEdit's `extend` selector grows a cuboid to include every point the
//! player adds. [`ExtendRegion`] therefore treats its points as an **explicit
//! axis-aligned box** over the min/max of the points, not as a convex hull.
//! Use [`ConvexPolyhedronRegion`] when a hull is wanted.

use std::fmt;

use glam::{IVec3, Vec3};

use crate::types::CuboidSelection;

/// Tolerance for all floating point containment tests.
const EPSILON: f32 = 1e-6;

/// A typed failure while parsing or constructing a region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegionError {
    /// A `//sel` name was not recognised.
    UnknownSelector(String),
    /// A shape parameter was missing, non-finite or otherwise invalid.
    InvalidParameter(String),
}

impl fmt::Display for RegionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSelector(name) => write!(f, "unknown selection shape '{name}'"),
            Self::InvalidParameter(message) => write!(f, "invalid region parameter: {message}"),
        }
    }
}

impl std::error::Error for RegionError {}

/// The canonical selector shape names.
///
/// This is the value returned by [`RegionShape::parse`]; the parser accepts the
/// WorldEdit `//sel` spellings and their common short aliases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RegionShape {
    Cuboid,
    Sphere,
    Ellipsoid,
    Cylinder,
    Convex,
    Polygon,
    Extend,
}

impl RegionShape {
    /// Parse a `//sel` selector name (case-insensitive, trimmed).
    pub fn parse(name: &str) -> Result<Self, RegionError> {
        let name = name.trim().to_ascii_lowercase();
        match name.as_str() {
            "cuboid" | "cub" | "c" => Ok(Self::Cuboid),
            "sphere" | "sph" | "s" => Ok(Self::Sphere),
            "ellipsoid" | "ellipse" | "el" => Ok(Self::Ellipsoid),
            "cylinder" | "cyl" | "cy" => Ok(Self::Cylinder),
            "convex" | "conv" | "polyhedron" | "ph" => Ok(Self::Convex),
            "poly" | "polygon" | "p" => Ok(Self::Polygon),
            "extend" | "ext" | "e" => Ok(Self::Extend),
            _ => Err(RegionError::UnknownSelector(name)),
        }
    }

    /// The name this shape is reported as by `//sel`.
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::Cuboid => "cuboid",
            Self::Sphere => "sphere",
            Self::Ellipsoid => "ellipsoid",
            Self::Cylinder => "cylinder",
            Self::Convex => "convex",
            Self::Polygon => "poly",
            Self::Extend => "extend",
        }
    }

    /// Every accepted selector spelling, canonical name first.
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Cuboid => &["cuboid", "cub", "c"],
            Self::Sphere => &["sphere", "sph", "s"],
            Self::Ellipsoid => &["ellipsoid", "ellipse", "el"],
            Self::Cylinder => &["cylinder", "cyl", "cy"],
            Self::Convex => &["convex", "conv", "polyhedron", "ph"],
            Self::Polygon => &["poly", "polygon", "p"],
            Self::Extend => &["extend", "ext", "e"],
        }
    }
}

/// A cardinal direction, matching the strings the command layer already uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    North,
    South,
    East,
    West,
    Up,
    Down,
}

impl Direction {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "north" => Some(Self::North),
            "south" => Some(Self::South),
            "east" => Some(Self::East),
            "west" => Some(Self::West),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }

    pub fn vector(self) -> IVec3 {
        match self {
            Self::North => IVec3::new(0, 0, -1),
            Self::South => IVec3::new(0, 0, 1),
            Self::East => IVec3::new(1, 0, 0),
            Self::West => IVec3::new(-1, 0, 0),
            Self::Up => IVec3::new(0, 1, 0),
            Self::Down => IVec3::new(0, -1, 0),
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::North => Self::South,
            Self::South => Self::North,
            Self::East => Self::West,
            Self::West => Self::East,
            Self::Up => Self::Down,
            Self::Down => Self::Up,
        }
    }
}

/// Optional parameters for [`RegionKind::from_corners_with`].
///
/// Every field overrides the value derived from the two corner positions.
#[derive(Clone, Debug, Default)]
pub struct RegionOptions {
    /// Sphere radius (`x` used), ellipsoid radii, or cylinder horizontal radii
    /// (`min(x, z)` used).
    pub radii: Option<Vec3>,
    /// Sphere/ellipsoid centre; for a cylinder only `x` and `z` are used.
    pub center: Option<Vec3>,
    /// Inclusive vertical extent for a cylinder, polygon or extend region.
    pub vertical: Option<(i32, i32)>,
    /// Explicit polygon vertices in world x/z, replacing the corner rectangle.
    pub polygon: Option<Vec<(f32, f32)>>,
    /// Explicit convex-hull vertices, replacing the corner box.
    pub hull: Option<Vec<Vec3>>,
    /// Explicit points for an extend selection.
    pub points: Option<Vec<IVec3>>,
}

/// A block selection shape.
pub trait Region: Send + Sync {
    /// Inclusive, normalized bounds.
    fn bounds(&self) -> (IVec3, IVec3);

    /// Whether `pos` is part of the region.
    fn contains(&self, pos: IVec3) -> bool;

    /// Iterate every block position, x fastest, then z, then y.
    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_>;

    /// Number of block positions in the region.
    fn volume(&self) -> u64 {
        self.iter().count() as u64
    }

    /// Grow the region by `amount`, optionally only towards one direction.
    fn expand(&mut self, amount: i32, direction: Option<Direction>);

    /// Shrink the region by `amount`, optionally only from one direction.
    fn contract(&mut self, amount: i32, direction: Option<Direction>);

    /// Restore the constructor invariants after external field changes.
    fn normalize(&mut self) {}
}

/// All concrete region kinds behind one dispatch enum.
#[derive(Clone, Debug, PartialEq)]
pub enum RegionKind {
    Cuboid(CuboidRegion),
    Sphere(SphereRegion),
    Ellipsoid(EllipsoidRegion),
    Cylinder(CylinderRegion),
    Convex(ConvexPolyhedronRegion),
    Polygon(PolygonRegion),
    Extend(ExtendRegion),
    Multi(MultiRegion),
}

impl RegionKind {
    /// Build a region from two corners using the shape's default parameters.
    pub fn from_corners(shape: RegionShape, pos1: IVec3, pos2: IVec3) -> Self {
        Self::from_corners_with(shape, pos1, pos2, RegionOptions::default())
            .expect("default region parameters are always valid")
    }

    /// Build a region from two corners plus optional shape parameters.
    pub fn from_corners_with(
        shape: RegionShape,
        pos1: IVec3,
        pos2: IVec3,
        options: RegionOptions,
    ) -> Result<Self, RegionError> {
        let (min, max) = normalize_corners(pos1, pos2);
        let size = (max - min + IVec3::ONE).max(IVec3::ONE);
        let center = box_center(min, max);

        match shape {
            RegionShape::Cuboid => Ok(Self::Cuboid(CuboidRegion::new(pos1, pos2))),
            RegionShape::Sphere => {
                let radius = options
                    .radii
                    .map(|radii| radii.x)
                    .unwrap_or(size.min_element() as f32 / 2.0);
                let center = options.center.unwrap_or(center);
                Ok(Self::Sphere(SphereRegion::new(center, radius)?))
            }
            RegionShape::Ellipsoid => {
                let radii = options.radii.unwrap_or(size.as_vec3() / 2.0);
                let center = options.center.unwrap_or(center);
                Ok(Self::Ellipsoid(EllipsoidRegion::new(center, radii)?))
            }
            RegionShape::Cylinder => {
                let radius = options
                    .radii
                    .map(|radii| radii.x.min(radii.z))
                    .unwrap_or(size.x.min(size.z) as f32 / 2.0);
                let center = options.center.unwrap_or(center);
                let (min_y, max_y) = options.vertical.unwrap_or((min.y, max.y));
                Ok(Self::Cylinder(CylinderRegion::new(
                    Vec3::new(center.x, 0.0, center.z),
                    radius,
                    min_y,
                    max_y,
                )?))
            }
            RegionShape::Convex => {
                let vertices = options.hull.unwrap_or_else(|| box_vertices(min, max));
                Ok(Self::Convex(ConvexPolyhedronRegion::new(vertices)?))
            }
            RegionShape::Polygon => {
                let vertices = options
                    .polygon
                    .unwrap_or_else(|| rectangle_vertices(min, max));
                let (min_y, max_y) = options.vertical.unwrap_or((min.y, max.y));
                Ok(Self::Polygon(PolygonRegion::new(vertices, min_y, max_y)?))
            }
            RegionShape::Extend => {
                let points = options.points.unwrap_or_else(|| vec![pos1, pos2]);
                Ok(Self::Extend(ExtendRegion::new(points)?))
            }
        }
    }

    /// Parse a selector name into a unit-sized region of that kind.
    ///
    /// Selection sessions only need the kind at `//sel` time; the geometry is
    /// rebuilt from the player's two corners with [`Self::from_corners`].
    pub fn parse_selector(name: &str) -> Result<Self, RegionError> {
        let shape = RegionShape::parse(name)?;
        Ok(Self::from_corners(shape, IVec3::ZERO, IVec3::ZERO))
    }

    /// Convert the legacy [`CuboidSelection`] (including its shape tag).
    pub fn from_selection(selection: &CuboidSelection) -> Self {
        match selection.shape {
            crate::types::SelectionShape::Cuboid => Self::Cuboid(CuboidRegion::from(selection)),
            crate::types::SelectionShape::Sphere => {
                Self::Sphere(SphereRegion::from_corners(selection.pos1, selection.pos2))
            }
            crate::types::SelectionShape::Cylinder => {
                Self::Cylinder(CylinderRegion::from_corners(selection.pos1, selection.pos2))
            }
        }
    }

    pub fn shape(&self) -> Option<RegionShape> {
        match self {
            Self::Cuboid(_) => Some(RegionShape::Cuboid),
            Self::Sphere(_) => Some(RegionShape::Sphere),
            Self::Ellipsoid(_) => Some(RegionShape::Ellipsoid),
            Self::Cylinder(_) => Some(RegionShape::Cylinder),
            Self::Convex(_) => Some(RegionShape::Convex),
            Self::Polygon(_) => Some(RegionShape::Polygon),
            Self::Extend(_) => Some(RegionShape::Extend),
            Self::Multi(_) => None,
        }
    }
}

impl Region for RegionKind {
    fn bounds(&self) -> (IVec3, IVec3) {
        match self {
            Self::Cuboid(region) => region.bounds(),
            Self::Sphere(region) => region.bounds(),
            Self::Ellipsoid(region) => region.bounds(),
            Self::Cylinder(region) => region.bounds(),
            Self::Convex(region) => region.bounds(),
            Self::Polygon(region) => region.bounds(),
            Self::Extend(region) => region.bounds(),
            Self::Multi(region) => region.bounds(),
        }
    }

    fn contains(&self, pos: IVec3) -> bool {
        match self {
            Self::Cuboid(region) => region.contains(pos),
            Self::Sphere(region) => region.contains(pos),
            Self::Ellipsoid(region) => region.contains(pos),
            Self::Cylinder(region) => region.contains(pos),
            Self::Convex(region) => region.contains(pos),
            Self::Polygon(region) => region.contains(pos),
            Self::Extend(region) => region.contains(pos),
            Self::Multi(region) => region.contains(pos),
        }
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        match self {
            Self::Cuboid(region) => region.iter(),
            Self::Sphere(region) => region.iter(),
            Self::Ellipsoid(region) => region.iter(),
            Self::Cylinder(region) => region.iter(),
            Self::Convex(region) => region.iter(),
            Self::Polygon(region) => region.iter(),
            Self::Extend(region) => region.iter(),
            Self::Multi(region) => region.iter(),
        }
    }

    fn volume(&self) -> u64 {
        match self {
            Self::Cuboid(region) => region.volume(),
            Self::Sphere(region) => region.volume(),
            Self::Ellipsoid(region) => region.volume(),
            Self::Cylinder(region) => region.volume(),
            Self::Convex(region) => region.volume(),
            Self::Polygon(region) => region.volume(),
            Self::Extend(region) => region.volume(),
            Self::Multi(region) => region.volume(),
        }
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        match self {
            Self::Cuboid(region) => region.expand(amount, direction),
            Self::Sphere(region) => region.expand(amount, direction),
            Self::Ellipsoid(region) => region.expand(amount, direction),
            Self::Cylinder(region) => region.expand(amount, direction),
            Self::Convex(region) => region.expand(amount, direction),
            Self::Polygon(region) => region.expand(amount, direction),
            Self::Extend(region) => region.expand(amount, direction),
            Self::Multi(region) => region.expand(amount, direction),
        }
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        match self {
            Self::Cuboid(region) => region.contract(amount, direction),
            Self::Sphere(region) => region.contract(amount, direction),
            Self::Ellipsoid(region) => region.contract(amount, direction),
            Self::Cylinder(region) => region.contract(amount, direction),
            Self::Convex(region) => region.contract(amount, direction),
            Self::Polygon(region) => region.contract(amount, direction),
            Self::Extend(region) => region.contract(amount, direction),
            Self::Multi(region) => region.contract(amount, direction),
        }
    }

    fn normalize(&mut self) {
        match self {
            Self::Cuboid(region) => region.normalize(),
            Self::Sphere(region) => region.normalize(),
            Self::Ellipsoid(region) => region.normalize(),
            Self::Cylinder(region) => region.normalize(),
            Self::Convex(region) => region.normalize(),
            Self::Polygon(region) => region.normalize(),
            Self::Extend(region) => region.normalize(),
            Self::Multi(region) => region.normalize(),
        }
    }
}

/// An axis-aligned cuboid region.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CuboidRegion {
    min: IVec3,
    max: IVec3,
}

impl CuboidRegion {
    pub fn new(pos1: IVec3, pos2: IVec3) -> Self {
        let (min, max) = normalize_corners(pos1, pos2);
        Self { min, max }
    }

    pub fn from_corners(pos1: IVec3, pos2: IVec3) -> Self {
        Self::new(pos1, pos2)
    }

    pub fn to_selection(&self, world_id: impl Into<crate::types::WorldId>) -> CuboidSelection {
        CuboidSelection::new(world_id, self.min, self.max)
    }
}

impl From<&CuboidSelection> for CuboidRegion {
    fn from(selection: &CuboidSelection) -> Self {
        Self::new(selection.pos1, selection.pos2)
    }
}

impl From<CuboidSelection> for CuboidRegion {
    fn from(selection: CuboidSelection) -> Self {
        Self::new(selection.pos1, selection.pos2)
    }
}

impl Region for CuboidRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        pos.cmpge(self.min).all() && pos.cmple(self.max).all()
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        iter_bounds(self.min, self.max, |pos| {
            pos.cmpge(self.min).all() && pos.cmple(self.max).all()
        })
    }

    fn volume(&self) -> u64 {
        let size = self.max - self.min + IVec3::ONE;
        size.x as u64 * size.y as u64 * size.z as u64
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, amount.max(0), direction);
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, -amount.max(0), direction);
    }

    fn normalize(&mut self) {
        let (min, max) = normalize_corners(self.min, self.max);
        self.min = min;
        self.max = max;
    }
}

/// A sphere region.
#[derive(Clone, Debug, PartialEq)]
pub struct SphereRegion {
    min: IVec3,
    max: IVec3,
    center: Vec3,
    radius: f32,
}

impl SphereRegion {
    pub fn new(center: Vec3, radius: f32) -> Result<Self, RegionError> {
        validate_finite("sphere center", center)?;
        if !radius.is_finite() || radius < 0.0 {
            return Err(RegionError::InvalidParameter(format!(
                "sphere radius must be finite and non-negative, got {radius}"
            )));
        }
        let (min, max) = bounds_from_extent(center, Vec3::splat(radius));
        Ok(Self {
            min,
            max,
            center,
            radius,
        })
    }

    pub fn from_corners(pos1: IVec3, pos2: IVec3) -> Self {
        let (min, max) = normalize_corners(pos1, pos2);
        let size = (max - min + IVec3::ONE).max(IVec3::ONE);
        let center = min.as_vec3() + (size - IVec3::ONE).as_vec3() / 2.0;
        let radius = size.min_element() as f32 / 2.0;
        Self {
            min,
            max,
            center,
            radius,
        }
    }

    fn rebuild_from_bounds(&mut self) {
        let size = (self.max - self.min + IVec3::ONE).max(IVec3::ONE);
        self.center = self.min.as_vec3() + (size - IVec3::ONE).as_vec3() / 2.0;
        self.radius = size.min_element() as f32 / 2.0;
    }
}

impl Region for SphereRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        if !pos.cmpge(self.min).all() || !pos.cmple(self.max).all() {
            return false;
        }
        (pos.as_vec3() - self.center).length() <= self.radius + EPSILON
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        let (min, max) = (self.min, self.max);
        iter_bounds(min, max, |pos| self.contains(pos))
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, amount.max(0), direction);
        self.rebuild_from_bounds();
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, -amount.max(0), direction);
        self.rebuild_from_bounds();
    }

    fn normalize(&mut self) {
        let (min, max) = normalize_corners(self.min, self.max);
        self.min = min;
        self.max = max;
        self.rebuild_from_bounds();
    }
}

/// An ellipsoid region with independent x/y/z radii.
#[derive(Clone, Debug, PartialEq)]
pub struct EllipsoidRegion {
    min: IVec3,
    max: IVec3,
    center: Vec3,
    radii: Vec3,
}

impl EllipsoidRegion {
    pub fn new(center: Vec3, radii: Vec3) -> Result<Self, RegionError> {
        validate_finite("ellipsoid center", center)?;
        validate_finite("ellipsoid radii", radii)?;
        if radii.x <= 0.0 || radii.y <= 0.0 || radii.z <= 0.0 {
            return Err(RegionError::InvalidParameter(format!(
                "ellipsoid radii must be positive, got {radii:?}"
            )));
        }
        let (min, max) = bounds_from_extent(center, radii);
        Ok(Self {
            min,
            max,
            center,
            radii,
        })
    }

    pub fn from_corners(pos1: IVec3, pos2: IVec3) -> Self {
        let (min, max) = normalize_corners(pos1, pos2);
        let size = (max - min + IVec3::ONE).max(IVec3::ONE);
        let center = min.as_vec3() + (size - IVec3::ONE).as_vec3() / 2.0;
        let radii = size.as_vec3() / 2.0;
        Self {
            min,
            max,
            center,
            radii,
        }
    }

    fn rebuild_from_bounds(&mut self) {
        let size = (self.max - self.min + IVec3::ONE).max(IVec3::ONE);
        self.center = self.min.as_vec3() + (size - IVec3::ONE).as_vec3() / 2.0;
        self.radii = size.as_vec3() / 2.0;
    }
}

impl Region for EllipsoidRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        if !pos.cmpge(self.min).all() || !pos.cmple(self.max).all() {
            return false;
        }
        let scaled = (pos.as_vec3() - self.center) / self.radii;
        scaled.length_squared() <= 1.0 + EPSILON
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        let (min, max) = (self.min, self.max);
        iter_bounds(min, max, |pos| self.contains(pos))
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, amount.max(0), direction);
        self.rebuild_from_bounds();
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, -amount.max(0), direction);
        self.rebuild_from_bounds();
    }

    fn normalize(&mut self) {
        let (min, max) = normalize_corners(self.min, self.max);
        self.min = min;
        self.max = max;
        self.rebuild_from_bounds();
    }
}

/// A vertical cylinder region.
#[derive(Clone, Debug, PartialEq)]
pub struct CylinderRegion {
    min: IVec3,
    max: IVec3,
    center_xz: Vec3,
    radius: f32,
}

impl CylinderRegion {
    pub fn new(center_xz: Vec3, radius: f32, min_y: i32, max_y: i32) -> Result<Self, RegionError> {
        validate_finite("cylinder center", center_xz)?;
        if !radius.is_finite() || radius < 0.0 {
            return Err(RegionError::InvalidParameter(format!(
                "cylinder radius must be finite and non-negative, got {radius}"
            )));
        }
        let (min_y, max_y) = if min_y <= max_y {
            (min_y, max_y)
        } else {
            (max_y, min_y)
        };
        let (mut min, mut max) = bounds_from_extent(
            Vec3::new(center_xz.x, 0.0, center_xz.z),
            Vec3::splat(radius),
        );
        min.y = min_y;
        max.y = max_y;
        Ok(Self {
            min,
            max,
            center_xz: Vec3::new(center_xz.x, 0.0, center_xz.z),
            radius,
        })
    }

    pub fn from_corners(pos1: IVec3, pos2: IVec3) -> Self {
        let (min, max) = normalize_corners(pos1, pos2);
        let size = (max - min + IVec3::ONE).max(IVec3::ONE);
        let center_xz = Vec3::new(
            min.x as f32 + (size.x - 1) as f32 / 2.0,
            0.0,
            min.z as f32 + (size.z - 1) as f32 / 2.0,
        );
        let radius = size.x.min(size.z) as f32 / 2.0;
        Self {
            min,
            max,
            center_xz,
            radius,
        }
    }

    fn rebuild_from_bounds(&mut self) {
        let size = (self.max - self.min + IVec3::ONE).max(IVec3::ONE);
        self.center_xz = Vec3::new(
            self.min.x as f32 + (size.x - 1) as f32 / 2.0,
            0.0,
            self.min.z as f32 + (size.z - 1) as f32 / 2.0,
        );
        self.radius = size.x.min(size.z) as f32 / 2.0;
    }
}

impl Region for CylinderRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        if !pos.cmpge(self.min).all() || !pos.cmple(self.max).all() {
            return false;
        }
        let delta = Vec3::new(
            pos.x as f32 - self.center_xz.x,
            0.0,
            pos.z as f32 - self.center_xz.z,
        );
        delta.length() <= self.radius + EPSILON
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        let (min, max) = (self.min, self.max);
        iter_bounds(min, max, |pos| self.contains(pos))
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, amount.max(0), direction);
        self.rebuild_from_bounds();
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, -amount.max(0), direction);
        self.rebuild_from_bounds();
    }

    fn normalize(&mut self) {
        let (min, max) = normalize_corners(self.min, self.max);
        self.min = min;
        self.max = max;
        self.rebuild_from_bounds();
    }
}

/// A convex polyhedron defined by its vertices.
///
/// Containment uses supporting half-spaces: every vertex triple defines a
/// candidate plane, and a plane that has all vertices on one side is a hull
/// face plane. A point is inside when it is on the inner side of every such
/// plane. Coplanar vertex sets are projected to 2D and tested as a convex
/// polygon so a flat or triangular hull still behaves sensibly.
#[derive(Clone, Debug, PartialEq)]
pub struct ConvexPolyhedronRegion {
    min: IVec3,
    max: IVec3,
    vertices: Vec<Vec3>,
}

impl ConvexPolyhedronRegion {
    pub fn new(vertices: Vec<Vec3>) -> Result<Self, RegionError> {
        for vertex in &vertices {
            validate_finite("convex vertex", *vertex)?;
        }
        let vertices = dedupe_vertices(vertices);
        if vertices.is_empty() {
            return Err(RegionError::InvalidParameter(
                "a convex polyhedron needs at least one vertex".to_owned(),
            ));
        }
        let (min, max) = bounds_from_vertices(&vertices);
        Ok(Self { min, max, vertices })
    }

    pub fn from_corners(pos1: IVec3, pos2: IVec3) -> Self {
        let (min, max) = normalize_corners(pos1, pos2);
        Self::new(box_vertices(min, max)).expect("box vertices are always valid")
    }

    pub fn vertices(&self) -> &[Vec3] {
        &self.vertices
    }

    fn rebuild_from_vertices(&mut self) {
        let (min, max) = bounds_from_vertices(&self.vertices);
        self.min = min;
        self.max = max;
    }

    fn resize_vertices(&mut self, amount: i32, direction: Option<Direction>) {
        if amount == 0 {
            return;
        }
        let delta = amount as f32;
        let (min, max) = bounds_from_vertices(&self.vertices);
        let center = box_center(min, max);
        let extent = (max - min + IVec3::ONE).as_vec3();
        let factor = |extent: f32| -> f32 {
            if extent <= EPSILON {
                1.0
            } else {
                ((extent + 2.0 * delta) / extent).max(0.0)
            }
        };
        let scale_x = matches!(direction, None | Some(Direction::East | Direction::West));
        let scale_z = matches!(direction, None | Some(Direction::North | Direction::South));
        let scale_y = matches!(direction, None | Some(Direction::Up | Direction::Down));
        let factor_x = if scale_x { factor(extent.x) } else { 1.0 };
        let factor_y = if scale_y { factor(extent.y) } else { 1.0 };
        let factor_z = if scale_z { factor(extent.z) } else { 1.0 };
        for vertex in &mut self.vertices {
            let offset = *vertex - center;
            *vertex = center
                + Vec3::new(
                    offset.x * factor_x,
                    offset.y * factor_y,
                    offset.z * factor_z,
                );
        }
        self.rebuild_from_vertices();
    }
}

impl Region for ConvexPolyhedronRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        if !pos.cmpge(self.min).all() || !pos.cmple(self.max).all() {
            return false;
        }
        let point = pos.as_vec3();
        if let Some((normal, distance)) = coplanar_plane(&self.vertices) {
            return point_in_coplanar_hull(point, &self.vertices, normal, distance);
        }
        if self.vertices.len() < 4 {
            return point_on_segment_cloud(point, &self.vertices);
        }

        let mut planes = 0usize;
        for i in 0..self.vertices.len() {
            for j in (i + 1)..self.vertices.len() {
                for k in (j + 1)..self.vertices.len() {
                    let a = self.vertices[i];
                    let b = self.vertices[j];
                    let c = self.vertices[k];
                    let normal = (b - a).cross(c - a);
                    let length = normal.length();
                    if length <= EPSILON {
                        continue;
                    }
                    let normal = normal / length;
                    let mut above = false;
                    let mut below = false;
                    for vertex in &self.vertices {
                        let side = (*vertex - a).dot(normal);
                        if side > EPSILON {
                            above = true;
                        } else if side < -EPSILON {
                            below = true;
                        }
                    }
                    if above && below {
                        continue;
                    }
                    let outward = if above { -normal } else { normal };
                    planes += 1;
                    if (point - a).dot(outward) > EPSILON {
                        return false;
                    }
                }
            }
        }
        if planes == 0 {
            point_on_segment_cloud(point, &self.vertices)
        } else {
            true
        }
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        let (min, max) = (self.min, self.max);
        iter_bounds(min, max, |pos| self.contains(pos))
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        self.resize_vertices(amount.max(0), direction);
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        self.resize_vertices(-amount.max(0), direction);
    }

    fn normalize(&mut self) {
        let (min, max) = normalize_corners(self.min, self.max);
        self.min = min;
        self.max = max;
        self.rebuild_from_vertices();
    }
}

/// A 2D polygon in the x/z plane, extruded vertically.
///
/// Points exactly on an edge count as inside (boundary-inclusive). The polygon
/// is not required to be convex; standard ray casting is used.
#[derive(Clone, Debug, PartialEq)]
pub struct PolygonRegion {
    min: IVec3,
    max: IVec3,
    vertices: Vec<(f32, f32)>,
    min_y: i32,
    max_y: i32,
}

impl PolygonRegion {
    pub fn new(vertices: Vec<(f32, f32)>, min_y: i32, max_y: i32) -> Result<Self, RegionError> {
        for (x, z) in &vertices {
            validate_finite("polygon vertex", Vec3::new(*x, 0.0, *z))?;
        }
        let vertices = dedupe_vertices_2d(vertices);
        if vertices.is_empty() {
            return Err(RegionError::InvalidParameter(
                "a polygon needs at least one vertex".to_owned(),
            ));
        }
        let (min_y, max_y) = if min_y <= max_y {
            (min_y, max_y)
        } else {
            (max_y, min_y)
        };
        let (mut min, mut max) = bounds_from_2d(&vertices);
        min.y = min_y;
        max.y = max_y;
        Ok(Self {
            min,
            max,
            vertices,
            min_y,
            max_y,
        })
    }

    pub fn from_corners(pos1: IVec3, pos2: IVec3) -> Self {
        let (min, max) = normalize_corners(pos1, pos2);
        Self::new(rectangle_vertices(min, max), min.y, max.y)
            .expect("rectangle vertices are always valid")
    }

    pub fn vertices(&self) -> &[(f32, f32)] {
        &self.vertices
    }

    fn rebuild_from_vertices(&mut self) {
        let (mut min, mut max) = bounds_from_2d(&self.vertices);
        min.y = self.min_y;
        max.y = self.max_y;
        self.min = min;
        self.max = max;
    }

    fn resize_polygon(&mut self, amount: i32, direction: Option<Direction>) {
        if amount == 0 {
            return;
        }
        let delta = amount as f32;
        let vertical = matches!(direction, None | Some(Direction::Up | Direction::Down));
        let horizontal = matches!(
            direction,
            None | Some(Direction::North | Direction::South | Direction::East | Direction::West)
        );

        if vertical {
            if amount >= 0 {
                self.min_y -= amount;
                self.max_y += amount;
            } else {
                let shrink = (-amount).min((self.max_y - self.min_y) / 2);
                self.min_y += shrink;
                self.max_y -= shrink;
            }
        }

        if horizontal {
            let (min, max) = bounds_from_2d(&self.vertices);
            let center = Vec3::new(
                (min.x + max.x) as f32 / 2.0,
                0.0,
                (min.z + max.z) as f32 / 2.0,
            );
            let extent_x = (max.x - min.x) as f32;
            let extent_z = (max.z - min.z) as f32;
            let factor = |extent: f32| -> f32 {
                if extent <= EPSILON {
                    1.0
                } else {
                    ((extent + 2.0 * delta) / extent).max(0.0)
                }
            };
            let scale_x = matches!(direction, None | Some(Direction::East | Direction::West));
            let scale_z = matches!(direction, None | Some(Direction::North | Direction::South));
            let factor_x = if scale_x { factor(extent_x) } else { 1.0 };
            let factor_z = if scale_z { factor(extent_z) } else { 1.0 };
            for (x, z) in &mut self.vertices {
                *x = center.x + (*x - center.x) * factor_x;
                *z = center.z + (*z - center.z) * factor_z;
            }
        }

        self.rebuild_from_vertices();
    }
}

impl Region for PolygonRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        if pos.y < self.min_y || pos.y > self.max_y {
            return false;
        }
        point_in_2d_polygon(pos.x as f32, pos.z as f32, &self.vertices)
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        let (min, max) = (self.min, self.max);
        iter_bounds(min, max, |pos| self.contains(pos))
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        self.resize_polygon(amount.max(0), direction);
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        self.resize_polygon(-amount.max(0), direction);
    }

    fn normalize(&mut self) {
        let (min, max) = normalize_corners(self.min, self.max);
        self.min = min;
        self.max = max;
        self.rebuild_from_vertices();
    }
}

/// A multi-point `extend` selection.
///
/// The points are kept for inspection, but containment is the **explicit
/// axis-aligned box** over their min/max. This mirrors WorldEdit's extending
/// cuboid selector: each click grows the box to include the new point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtendRegion {
    min: IVec3,
    max: IVec3,
    points: Vec<IVec3>,
}

impl ExtendRegion {
    pub fn new(points: Vec<IVec3>) -> Result<Self, RegionError> {
        if points.is_empty() {
            return Err(RegionError::InvalidParameter(
                "an extend selection needs at least one point".to_owned(),
            ));
        }
        let mut min = points[0];
        let mut max = points[0];
        for point in &points[1..] {
            min = min.min(*point);
            max = max.max(*point);
        }
        Ok(Self { min, max, points })
    }

    pub fn from_corners(pos1: IVec3, pos2: IVec3) -> Self {
        Self::new(vec![pos1, pos2]).expect("two points are always valid")
    }

    pub fn points(&self) -> &[IVec3] {
        &self.points
    }

    pub fn push(&mut self, point: IVec3) {
        self.points.push(point);
        self.min = self.min.min(point);
        self.max = self.max.max(point);
    }
}

impl Region for ExtendRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        (self.min, self.max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        pos.cmpge(self.min).all() && pos.cmple(self.max).all()
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        iter_bounds(self.min, self.max, |pos| {
            pos.cmpge(self.min).all() && pos.cmple(self.max).all()
        })
    }

    fn volume(&self) -> u64 {
        let size = self.max - self.min + IVec3::ONE;
        size.x as u64 * size.y as u64 * size.z as u64
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, amount.max(0), direction);
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        resize_bounds(&mut self.min, &mut self.max, -amount.max(0), direction);
    }

    fn normalize(&mut self) {
        let (min, max) = normalize_corners(self.min, self.max);
        self.min = min;
        self.max = max;
    }
}

/// A union of several regions.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiRegion {
    regions: Vec<RegionKind>,
}

impl MultiRegion {
    pub fn new(regions: Vec<RegionKind>) -> Self {
        Self { regions }
    }

    pub fn regions(&self) -> &[RegionKind] {
        &self.regions
    }

    pub fn push(&mut self, region: RegionKind) {
        self.regions.push(region);
    }
}

impl Region for MultiRegion {
    fn bounds(&self) -> (IVec3, IVec3) {
        let mut iter = self.regions.iter();
        let Some(first) = iter.next() else {
            return (IVec3::ZERO, IVec3::ZERO);
        };
        let (mut min, mut max) = first.bounds();
        for region in iter {
            let (region_min, region_max) = region.bounds();
            min = min.min(region_min);
            max = max.max(region_max);
        }
        (min, max)
    }

    fn contains(&self, pos: IVec3) -> bool {
        self.regions.iter().any(|region| region.contains(pos))
    }

    fn iter(&self) -> Box<dyn Iterator<Item = IVec3> + '_> {
        let (min, max) = self.bounds();
        iter_bounds(min, max, |pos| self.contains(pos))
    }

    fn expand(&mut self, amount: i32, direction: Option<Direction>) {
        for region in &mut self.regions {
            region.expand(amount, direction);
        }
    }

    fn contract(&mut self, amount: i32, direction: Option<Direction>) {
        for region in &mut self.regions {
            region.contract(amount, direction);
        }
    }

    fn normalize(&mut self) {
        for region in &mut self.regions {
            region.normalize();
        }
    }
}

fn normalize_corners(pos1: IVec3, pos2: IVec3) -> (IVec3, IVec3) {
    (pos1.min(pos2), pos1.max(pos2))
}

fn box_center(min: IVec3, max: IVec3) -> Vec3 {
    let size = (max - min + IVec3::ONE).max(IVec3::ONE);
    min.as_vec3() + (size - IVec3::ONE).as_vec3() / 2.0
}

fn validate_finite(label: &str, value: Vec3) -> Result<(), RegionError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(RegionError::InvalidParameter(format!(
            "{label} must be finite, got {value:?}"
        )))
    }
}

fn bounds_from_extent(center: Vec3, half: Vec3) -> (IVec3, IVec3) {
    let low = center - half;
    let high = center + half;
    let min = IVec3::new(
        low.x.ceil() as i32,
        low.y.ceil() as i32,
        low.z.ceil() as i32,
    );
    let max = IVec3::new(
        high.x.floor() as i32,
        high.y.floor() as i32,
        high.z.floor() as i32,
    );
    (min, max.max(min))
}

fn bounds_from_vertices(vertices: &[Vec3]) -> (IVec3, IVec3) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for vertex in vertices {
        min = min.min(*vertex);
        max = max.max(*vertex);
    }
    let min = IVec3::new(
        min.x.floor() as i32,
        min.y.floor() as i32,
        min.z.floor() as i32,
    );
    let max = IVec3::new(
        max.x.ceil() as i32,
        max.y.ceil() as i32,
        max.z.ceil() as i32,
    );
    (min, max.max(min))
}

fn bounds_from_2d(vertices: &[(f32, f32)]) -> (IVec3, IVec3) {
    let mut min_x = f32::INFINITY;
    let mut min_z = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_z = f32::NEG_INFINITY;
    for (x, z) in vertices {
        min_x = min_x.min(*x);
        min_z = min_z.min(*z);
        max_x = max_x.max(*x);
        max_z = max_z.max(*z);
    }
    let min = IVec3::new(min_x.floor() as i32, 0, min_z.floor() as i32);
    let max = IVec3::new(max_x.ceil() as i32, 0, max_z.ceil() as i32);
    (min, max.max(min))
}

fn box_vertices(min: IVec3, max: IVec3) -> Vec<Vec3> {
    let mut vertices = Vec::with_capacity(8);
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                vertices.push(Vec3::new(x as f32, y as f32, z as f32));
            }
        }
    }
    vertices
}

fn rectangle_vertices(min: IVec3, max: IVec3) -> Vec<(f32, f32)> {
    vec![
        (min.x as f32, min.z as f32),
        (max.x as f32, min.z as f32),
        (max.x as f32, max.z as f32),
        (min.x as f32, max.z as f32),
    ]
}

fn dedupe_vertices(vertices: Vec<Vec3>) -> Vec<Vec3> {
    let mut unique: Vec<Vec3> = Vec::with_capacity(vertices.len());
    for vertex in vertices {
        if !unique
            .iter()
            .any(|existing| existing.distance(vertex) <= EPSILON)
        {
            unique.push(vertex);
        }
    }
    unique
}

fn dedupe_vertices_2d(vertices: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    let mut unique: Vec<(f32, f32)> = Vec::with_capacity(vertices.len());
    for vertex in vertices {
        if !unique.iter().any(|existing| {
            (existing.0 - vertex.0).abs() <= EPSILON && (existing.1 - vertex.1).abs() <= EPSILON
        }) {
            unique.push(vertex);
        }
    }
    unique
}

fn resize_bounds(min: &mut IVec3, max: &mut IVec3, amount: i32, direction: Option<Direction>) {
    if amount >= 0 {
        let amount = amount.max(0);
        match direction {
            None => {
                *min -= IVec3::splat(amount);
                *max += IVec3::splat(amount);
            }
            Some(direction) => match direction {
                Direction::North => min.z -= amount,
                Direction::South => max.z += amount,
                Direction::East => max.x += amount,
                Direction::West => min.x -= amount,
                Direction::Up => max.y += amount,
                Direction::Down => min.y -= amount,
            },
        }
    } else {
        let amount = -amount;
        match direction {
            None => {
                let size = *max - *min + IVec3::ONE;
                let limit = ((size - IVec3::ONE) / 2).max(IVec3::ZERO);
                let shrink = IVec3::splat(amount).min(limit).max(IVec3::ZERO);
                *min += shrink;
                *max -= shrink;
            }
            Some(direction) => match direction {
                Direction::North => min.z = (min.z + amount).min(max.z),
                Direction::South => max.z = (max.z - amount).max(min.z),
                Direction::East => max.x = (max.x - amount).max(min.x),
                Direction::West => min.x = (min.x + amount).min(max.x),
                Direction::Up => max.y = (max.y - amount).max(min.y),
                Direction::Down => min.y = (min.y + amount).min(max.y),
            },
        }
    }
}

fn iter_bounds<'a, F>(min: IVec3, max: IVec3, contains: F) -> Box<dyn Iterator<Item = IVec3> + 'a>
where
    F: Fn(IVec3) -> bool + 'a,
{
    Box::new(BoundsIter {
        min,
        max,
        pos: min,
        contains,
        done: false,
    })
}

/// Deterministic block iterator: x fastest, then z, then y.
struct BoundsIter<F> {
    min: IVec3,
    max: IVec3,
    pos: IVec3,
    contains: F,
    done: bool,
}

impl<F> Iterator for BoundsIter<F>
where
    F: Fn(IVec3) -> bool,
{
    type Item = IVec3;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.done {
                return None;
            }
            let current = self.pos;
            if self.pos.x < self.max.x {
                self.pos.x += 1;
            } else if self.pos.z < self.max.z {
                self.pos.x = self.min.x;
                self.pos.z += 1;
            } else if self.pos.y < self.max.y {
                self.pos.x = self.min.x;
                self.pos.z = self.min.z;
                self.pos.y += 1;
            } else {
                self.done = true;
            }
            if (self.contains)(current) {
                return Some(current);
            }
        }
    }
}

fn coplanar_plane(vertices: &[Vec3]) -> Option<(Vec3, f32)> {
    let a = *vertices.first()?;
    for i in 1..vertices.len() {
        for j in (i + 1)..vertices.len() {
            let normal = (vertices[i] - a).cross(vertices[j] - a);
            let length = normal.length();
            if length <= EPSILON {
                continue;
            }
            let normal = normal / length;
            let distance = a.dot(normal);
            if vertices
                .iter()
                .all(|vertex| (vertex.dot(normal) - distance).abs() <= EPSILON)
            {
                return Some((normal, distance));
            }
        }
    }
    None
}

fn point_in_coplanar_hull(point: Vec3, vertices: &[Vec3], normal: Vec3, distance: f32) -> bool {
    if (point.dot(normal) - distance).abs() > EPSILON {
        return false;
    }
    let dominant = if normal.x.abs() >= normal.y.abs() && normal.x.abs() >= normal.z.abs() {
        0
    } else if normal.y.abs() >= normal.z.abs() {
        1
    } else {
        2
    };
    let project = |vertex: Vec3| -> (f32, f32) {
        match dominant {
            0 => (vertex.y, vertex.z),
            1 => (vertex.x, vertex.z),
            _ => (vertex.x, vertex.y),
        }
    };
    let projected = vertices.iter().map(|vertex| project(*vertex)).collect();
    let hull = convex_hull_2d(projected);
    let (px, pz) = project(point);
    point_in_2d_polygon(px, pz, &hull)
}

fn convex_hull_2d(mut points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup_by(|a, b| (a.0 - b.0).abs() <= EPSILON && (a.1 - b.1).abs() <= EPSILON);
    if points.len() <= 1 {
        return points;
    }
    let cross = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    let mut lower: Vec<(f32, f32)> = Vec::new();
    for &point in &points {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], point) <= EPSILON
        {
            lower.pop();
        }
        lower.push(point);
    }
    let mut upper: Vec<(f32, f32)> = Vec::new();
    for &point in points.iter().rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], point) <= EPSILON
        {
            upper.pop();
        }
        upper.push(point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn point_in_2d_polygon(x: f32, z: f32, vertices: &[(f32, f32)]) -> bool {
    match vertices.len() {
        0 => false,
        1 => (x - vertices[0].0).abs() <= EPSILON && (z - vertices[0].1).abs() <= EPSILON,
        2 => point_on_segment_2d(x, z, vertices[0], vertices[1]),
        _ => {
            let mut inside = false;
            let mut j = vertices.len() - 1;
            for i in 0..vertices.len() {
                let (x1, z1) = vertices[i];
                let (x2, z2) = vertices[j];
                if point_on_segment_2d(x, z, (x1, z1), (x2, z2)) {
                    return true;
                }
                if (z1 > z) != (z2 > z) && x < (x2 - x1) * (z - z1) / (z2 - z1) + x1 {
                    inside = !inside;
                }
                j = i;
            }
            inside
        }
    }
}

fn point_on_segment_2d(x: f32, z: f32, a: (f32, f32), b: (f32, f32)) -> bool {
    let dx = b.0 - a.0;
    let dz = b.1 - a.1;
    let length_squared = dx * dx + dz * dz;
    if length_squared <= EPSILON {
        return (x - a.0).abs() <= EPSILON && (z - a.1).abs() <= EPSILON;
    }
    let t = ((x - a.0) * dx + (z - a.1) * dz) / length_squared;
    if !(0.0..=1.0).contains(&t) {
        return false;
    }
    let nearest_x = a.0 + t * dx;
    let nearest_z = a.1 + t * dz;
    (x - nearest_x).abs() <= EPSILON && (z - nearest_z).abs() <= EPSILON
}

fn point_on_segment_cloud(point: Vec3, vertices: &[Vec3]) -> bool {
    match vertices.len() {
        0 => false,
        1 => point.distance(vertices[0]) <= EPSILON,
        _ => {
            for i in 0..vertices.len() {
                for j in (i + 1)..vertices.len() {
                    if point_on_segment_3d(point, vertices[i], vertices[j]) {
                        return true;
                    }
                }
            }
            false
        }
    }
}

fn point_on_segment_3d(point: Vec3, a: Vec3, b: Vec3) -> bool {
    let direction = b - a;
    let length_squared = direction.length_squared();
    if length_squared <= EPSILON {
        return point.distance(a) <= EPSILON;
    }
    let t = ((point - a).dot(direction) / length_squared).clamp(0.0, 1.0);
    point.distance(a + direction * t) <= EPSILON
}
