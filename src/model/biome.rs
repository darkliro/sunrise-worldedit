//! Dense biome lattices for `//copy -b` / `//paste -b`.
//!
//! A [`BiomeGrid`] is a **full** block-resolution lattice, not a sparse diff:
//! paste must reproduce the sampled region even where neighbouring cells share
//! the same biome. Sampling is taken from [`WorldEditWorld::biome_at`], which is
//! the biome a player sees at a block position (vanilla `LevelReader.getBiome`),
//! and writing goes through [`WorldEditWorld::set_biome`].
//!
//! ## Index order
//!
//! Cells are stored in one `Vec`, with local coordinate `(x, y, z)` at
//! `x + size.x * (z + size.z * y)`: **x fastest, then z, then y**. This matches
//! [`CuboidSelection::iter`] and keeps the capture/paste/change-list order
//! deterministic.
//!
//! ## Sampling shape
//!
//! The lattice is always a full cuboid over the selection's bounding box. A
//! sphere or cylinder selection therefore contributes its bounding box, because
//! biomes are sampled per cell with no block mask (WorldEdit's `-a`/`-m` do not
//! filter biomes).
//!
//! ## Missing cells
//!
//! [`BiomeGrid::capture`] fails with a typed error when a cell is unavailable
//! rather than inventing a value. [`BiomeGrid::capture_with_fallback`] is the
//! explicit opt-in to fill such cells with a caller-provided biome. `MemoryWorld`
//! reports `None` for a position it has never seen, so tests that model a loaded
//! world must seed the source region first.
//!
//! ## Clipboard conversion
//!
//! [`crate::types::BiomeClipboard`] stores cells in a `BTreeMap<IVec3, BiomeId>`,
//! but glam's `IVec3` does not implement `Ord`, so no map entry can be inserted
//! or read. This module therefore stops at [`BiomeGrid`]; a conversion needs a
//! `types.rs` change (an ordered key type), which is out of this work package.

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::types::{BiomeId, CuboidSelection, Rotation, Rotation3};
use crate::world::{WorldEditWorld, chunk_of};

/// A dense block-resolution biome lattice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BiomeGrid {
    /// Extent on every axis; always at least one block per axis.
    pub size: IVec3,
    /// `size.x * size.y * size.z` cells in x-fastest, then z, then y order.
    pub cells: Vec<BiomeId>,
}

impl BiomeGrid {
    /// Build a grid from an explicit size and cell vector.
    ///
    /// Fails with a parse error when `cells.len()` does not equal the volume of
    /// `size`, or with [`WorldEditError::InvalidSize`] when an axis is not
    /// positive.
    pub fn new(size: IVec3, cells: Vec<BiomeId>) -> Result<Self> {
        if size.x <= 0 || size.y <= 0 || size.z <= 0 {
            return Err(WorldEditError::InvalidSize(size));
        }
        let expected = size.x as usize * size.y as usize * size.z as usize;
        if cells.len() != expected {
            return Err(WorldEditError::Parse(format!(
                "biome grid holds {} cells, expected {expected} for size {size}",
                cells.len()
            )));
        }
        Ok(Self { size, cells })
    }

    /// A grid of `size` filled with one biome.
    pub fn filled(size: IVec3, biome: impl Into<String>) -> Result<Self> {
        let biome = BiomeId::new(biome);
        if size.x <= 0 || size.y <= 0 || size.z <= 0 {
            return Err(WorldEditError::InvalidSize(size));
        }
        let volume = size.x as usize * size.y as usize * size.z as usize;
        Ok(Self {
            size,
            cells: vec![biome; volume],
        })
    }

    /// Number of cells in the lattice.
    pub fn volume(&self) -> usize {
        self.cells.len()
    }

    /// The cell at a local coordinate, or `None` when it is outside the lattice.
    pub fn get(&self, local: IVec3) -> Option<&BiomeId> {
        self.index_of(local).map(|index| &self.cells[index])
    }

    /// Replace the cell at a local coordinate, returning the previous value.
    pub fn set(&mut self, local: IVec3, biome: impl Into<BiomeId>) -> Option<BiomeId> {
        let index = self.index_of(local)?;
        Some(std::mem::replace(&mut self.cells[index], biome.into()))
    }

    /// Every cell with its local coordinate, in x-fastest, then z, then y order.
    pub fn iter(&self) -> impl Iterator<Item = (IVec3, &BiomeId)> + '_ {
        let size = self.size;
        self.cells.iter().enumerate().map(move |(index, biome)| {
            let x = index % size.x as usize;
            let rest = index / size.x as usize;
            let z = rest % size.z as usize;
            let y = rest / size.z as usize;
            (IVec3::new(x as i32, y as i32, z as i32), biome)
        })
    }

    /// Capture the biome of every block in the selection's bounding box.
    ///
    /// A cell the world cannot answer fails with
    /// [`WorldEditError::ChunkNotLoaded`]; nothing is written.
    pub fn capture<W: WorldEditWorld + ?Sized>(
        world: &W,
        selection: &CuboidSelection,
    ) -> Result<Self> {
        Self::capture_with_fallback(world, selection, None)
    }

    /// Capture, filling cells the world cannot answer with `fallback`.
    ///
    /// `None` means "fail" and behaves exactly like [`Self::capture`]. The
    /// fallback is explicit so a host that knows a sensible default (for
    /// example the level's default biome) can opt in without the engine
    /// silently inventing one.
    pub fn capture_with_fallback<W: WorldEditWorld + ?Sized>(
        world: &W,
        selection: &CuboidSelection,
        fallback: Option<&BiomeId>,
    ) -> Result<Self> {
        let min = selection.min();
        let max = selection.max();
        let size = selection.size();
        let volume = size.x as usize * size.y as usize * size.z as usize;
        let mut cells = Vec::with_capacity(volume);
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                for x in min.x..=max.x {
                    let pos = IVec3::new(x, y, z);
                    match world.biome_at(pos) {
                        Some(biome) => cells.push(biome),
                        None => match fallback {
                            Some(biome) => cells.push(biome.clone()),
                            None => {
                                return Err(WorldEditError::ChunkNotLoaded(chunk_of(pos)));
                            }
                        },
                    }
                }
            }
        }
        Ok(Self { size, cells })
    }

    /// Write the grid so its local origin lands at `target_min`.
    ///
    /// One [`BiomeChange`] is recorded per cell whose value actually changed,
    /// in x-fastest, then z, then y order. `before` is `None` when the world
    /// could not report the old biome; such a cell is still written and is
    /// explicitly non-undoable.
    ///
    /// `set_biome` errors abort the paste and are returned unchanged.
    pub fn paste<W: WorldEditWorld + ?Sized>(
        world: &mut W,
        target_min: IVec3,
        grid: &BiomeGrid,
        options: &BiomePasteOptions,
    ) -> Result<BiomePaste> {
        let mut result = BiomePaste::default();
        for (local, after) in grid.iter() {
            let target = target_min + local;
            let before = world.biome_at(target);
            if options.preview {
                if before.as_ref() != Some(after) {
                    result.changed += 1;
                    result.changes.push(BiomeChange {
                        pos: target,
                        before,
                        after: after.clone(),
                    });
                }
                continue;
            }
            if world.set_biome(target, after)? {
                result.changed += 1;
                result.changes.push(BiomeChange {
                    pos: target,
                    before,
                    after: after.clone(),
                });
            }
        }
        Ok(result)
    }

    /// Rotate quarter turns around Y, then X, then Z, matching [`Rotation3`].
    pub fn rotated(&self, rotation: Rotation3) -> Self {
        self.rotate_y(rotation.y)
            .rotate_x(rotation.x)
            .rotate_z(rotation.z)
    }

    /// Rotate `rotation` quarter turns around the Y axis (positive is clockwise
    /// in the XZ plane: `(x, y, z) -> (size.z - 1 - z, y, x)`).
    pub fn rotate_y(&self, rotation: Rotation) -> Self {
        self.apply_rotation(rotation, Self::rotate_y_once)
    }

    /// Rotate `rotation` quarter turns around the X axis
    /// (`(x, y, z) -> (x, size.z - 1 - z, y)`).
    pub fn rotate_x(&self, rotation: Rotation) -> Self {
        self.apply_rotation(rotation, Self::rotate_x_once)
    }

    /// Rotate `rotation` quarter turns around the Z axis
    /// (`(x, y, z) -> (size.y - 1 - y, x, z)`).
    pub fn rotate_z(&self, rotation: Rotation) -> Self {
        self.apply_rotation(rotation, Self::rotate_z_once)
    }

    /// Mirror the lattice along the axis named by `flip`.
    ///
    /// A flip is a reflection, so opposite directions describe the same
    /// mapping: `East`/`West` mirror X, `Up`/`Down` mirror Y and
    /// `North`/`South` mirror Z. The six directions are kept distinct so a
    /// caller can pass the direction a player used.
    pub fn flipped(&self, flip: BiomeFlip) -> Self {
        let size = self.size;
        match flip {
            BiomeFlip::East | BiomeFlip::West => {
                self.remapped(size, |pos| IVec3::new(size.x - 1 - pos.x, pos.y, pos.z))
            }
            BiomeFlip::Up | BiomeFlip::Down => {
                self.remapped(size, |pos| IVec3::new(pos.x, size.y - 1 - pos.y, pos.z))
            }
            BiomeFlip::North | BiomeFlip::South => {
                self.remapped(size, |pos| IVec3::new(pos.x, pos.y, size.z - 1 - pos.z))
            }
        }
    }

    fn apply_rotation(&self, rotation: Rotation, once: fn(&Self) -> Self) -> Self {
        let mut out = self.clone();
        for _ in 0..rotation.steps() {
            out = once(&out);
        }
        out
    }

    fn rotate_y_once(&self) -> Self {
        let dst_size = IVec3::new(self.size.z, self.size.y, self.size.x);
        self.remapped(dst_size, |pos| {
            // Inverse of `(x, y, z) -> (size.z - 1 - z, y, x)`.
            IVec3::new(pos.z, pos.y, self.size.z - 1 - pos.x)
        })
    }

    fn rotate_x_once(&self) -> Self {
        let dst_size = IVec3::new(self.size.x, self.size.z, self.size.y);
        self.remapped(dst_size, |pos| {
            // Inverse of `(x, y, z) -> (x, size.z - 1 - z, y)`.
            IVec3::new(pos.x, pos.z, self.size.z - 1 - pos.y)
        })
    }

    fn rotate_z_once(&self) -> Self {
        let dst_size = IVec3::new(self.size.y, self.size.x, self.size.z);
        self.remapped(dst_size, |pos| {
            // Inverse of `(x, y, z) -> (size.y - 1 - y, x, z)`.
            IVec3::new(pos.y, self.size.y - 1 - pos.x, pos.z)
        })
    }

    /// Build a lattice of `size` whose cell at `pos` comes from `source_of(pos)`.
    fn remapped(&self, size: IVec3, source_of: impl Fn(IVec3) -> IVec3) -> Self {
        let volume = size.x as usize * size.y as usize * size.z as usize;
        let mut cells = Vec::with_capacity(volume);
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    let source = source_of(IVec3::new(x, y, z));
                    cells.push(
                        self.get(source)
                            .expect("biome transform inverse mapping stays inside the lattice")
                            .clone(),
                    );
                }
            }
        }
        Self { size, cells }
    }

    fn index_of(&self, local: IVec3) -> Option<usize> {
        if local.x < 0
            || local.y < 0
            || local.z < 0
            || local.x >= self.size.x
            || local.y >= self.size.y
            || local.z >= self.size.z
        {
            return None;
        }
        Some(
            local.x as usize
                + self.size.x as usize
                    * (local.z as usize + self.size.z as usize * local.y as usize),
        )
    }
}

/// The axis named by a flip. Opposite directions are identical reflections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BiomeFlip {
    East,
    West,
    Up,
    Down,
    North,
    South,
}

/// Which of the three axes a [`BiomeFlip`] mirrors.
impl BiomeFlip {
    pub fn axis(self) -> char {
        match self {
            Self::East | Self::West => 'x',
            Self::Up | Self::Down => 'y',
            Self::North | Self::South => 'z',
        }
    }
}

/// Options for [`BiomeGrid::paste`].
///
/// Biome pastes are independent of block filtering, so WorldEdit's `-a`
/// (ignore air) and `-m` (source mask) have no counterpart here and are omitted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BiomePasteOptions {
    /// Compute the changes but do not write anything (`-n`).
    pub preview: bool,
}

/// One cell written by a biome paste, for history and undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BiomeChange {
    /// Block position passed to `set_biome`.
    pub pos: IVec3,
    /// The old biome, or `None` when the world could not report it (that cell
    /// is not undoable).
    pub before: Option<BiomeId>,
    /// The biome written.
    pub after: BiomeId,
}

/// The outcome of [`BiomeGrid::paste`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BiomePaste {
    /// Number of cells whose biome changed.
    pub changed: usize,
    /// One entry per changed cell, in paste order.
    pub changes: Vec<BiomeChange>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(size: (i32, i32, i32)) -> BiomeGrid {
        let size = IVec3::new(size.0, size.1, size.2);
        let mut cells = Vec::new();
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    cells.push(BiomeId::new(format!("test:{x}_{y}_{z}")));
                }
            }
        }
        BiomeGrid::new(size, cells).expect("grid")
    }

    #[test]
    fn index_order_is_x_then_z_then_y() {
        let grid = grid((2, 2, 2));
        assert_eq!(
            grid.get(IVec3::new(0, 0, 1)).unwrap().as_str(),
            "test:0_0_1"
        );
        assert_eq!(
            grid.get(IVec3::new(1, 1, 1)).unwrap().as_str(),
            "test:1_1_1"
        );
        let order: Vec<&str> = grid.iter().map(|(_, biome)| biome.as_str()).collect();
        assert_eq!(
            order,
            [
                "test:0_0_0",
                "test:1_0_0",
                "test:0_0_1",
                "test:1_0_1",
                "test:0_1_0",
                "test:1_1_0",
                "test:0_1_1",
                "test:1_1_1",
            ]
        );
    }

    #[test]
    fn rotations_are_identity_after_four_turns_and_round_trip() {
        let source = grid((2, 3, 4));
        for rotate in [
            BiomeGrid::rotate_y as fn(&BiomeGrid, Rotation) -> BiomeGrid,
            BiomeGrid::rotate_x,
            BiomeGrid::rotate_z,
        ] {
            let mut turned = source.clone();
            for _ in 0..4 {
                turned = rotate(&turned, Rotation::Clockwise90);
            }
            assert_eq!(turned, source);

            let there = rotate(&source, Rotation::Clockwise90);
            let back = rotate(&there, Rotation::Clockwise270);
            assert_eq!(back, source);

            let half = rotate(&source, Rotation::Clockwise180);
            assert_eq!(rotate(&half, Rotation::Clockwise180), source);
        }
    }

    #[test]
    fn rotation_maps_corners_exactly() {
        let source = grid((2, 3, 4));
        let y = source.rotate_y(Rotation::Clockwise90);
        assert_eq!(y.size, IVec3::new(4, 3, 2));
        assert_eq!(y.get(IVec3::new(3, 0, 0)), source.get(IVec3::new(0, 0, 0)));
        assert_eq!(y.get(IVec3::new(0, 2, 1)), source.get(IVec3::new(1, 2, 3)));

        let x = source.rotate_x(Rotation::Clockwise90);
        assert_eq!(x.size, IVec3::new(2, 4, 3));
        assert_eq!(x.get(IVec3::new(0, 3, 0)), source.get(IVec3::new(0, 0, 0)));

        let z = source.rotate_z(Rotation::Clockwise90);
        assert_eq!(z.size, IVec3::new(3, 2, 4));
        assert_eq!(z.get(IVec3::new(2, 0, 0)), source.get(IVec3::new(0, 0, 0)));
    }

    #[test]
    fn every_flip_is_its_own_inverse() {
        let source = grid((2, 3, 4));
        for flip in [
            BiomeFlip::East,
            BiomeFlip::West,
            BiomeFlip::Up,
            BiomeFlip::Down,
            BiomeFlip::North,
            BiomeFlip::South,
        ] {
            assert_eq!(source.flipped(flip).flipped(flip), source);
        }
        assert_eq!(
            source.flipped(BiomeFlip::East),
            source.flipped(BiomeFlip::West)
        );
        assert_eq!(source.flipped(BiomeFlip::East).size, source.size);
        assert_eq!(
            source.flipped(BiomeFlip::North).get(IVec3::new(0, 0, 0)),
            source.get(IVec3::new(0, 0, 3))
        );
    }

    #[test]
    fn rejects_malformed_grids() {
        let biome = BiomeId::new("test:plains");
        assert!(BiomeGrid::new(IVec3::new(2, 2, 2), vec![biome.clone()]).is_err());
        assert!(BiomeGrid::new(IVec3::new(0, 1, 1), Vec::new()).is_err());
        assert!(BiomeGrid::filled(IVec3::new(0, 1, 1), biome.as_str()).is_err());
    }
}
