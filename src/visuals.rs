//! Server-side particle rendering of active selections.

use std::collections::HashMap;

use glam::{IVec3, Vec3};

use crate::types::CuboidSelection;
use crate::world::ParticleSink;

/// The vanilla particle drawn on selection edges.
pub const SELECTION_PARTICLE: &str = "minecraft:end_rod";
/// Ticks between two full redraws (`5..=10` keeps the outline visible).
pub const DEFAULT_INTERVAL_TICKS: u32 = 8;

#[derive(Clone, Debug)]
pub struct SelectionVisualizer {
    active: HashMap<String, CuboidSelection>,
    pub interval_ticks: u32,
}

impl Default for SelectionVisualizer {
    fn default() -> Self {
        Self {
            active: HashMap::new(),
            interval_ticks: DEFAULT_INTERVAL_TICKS,
        }
    }
}

impl SelectionVisualizer {
    pub fn new(interval_ticks: u32) -> Self {
        Self {
            active: HashMap::new(),
            interval_ticks: interval_ticks.clamp(5, 10),
        }
    }

    pub fn set(&mut self, player: &str, selection: CuboidSelection) {
        self.active.insert(player.to_owned(), selection);
    }

    pub fn remove(&mut self, player: &str) {
        self.active.remove(player);
    }

    pub fn selection(&self, player: &str) -> Option<&CuboidSelection> {
        self.active.get(player)
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// Number of players with a drawn selection.
    pub fn active(&self) -> usize {
        self.active.len()
    }

    /// Change the redraw interval, clamped to the visible range.
    pub fn set_interval(&mut self, interval_ticks: u32) {
        self.interval_ticks = interval_ticks.clamp(5, 10);
    }

    /// Redraw every active selection when the interval elapsed.
    pub fn tick(&mut self, tick: u64, sink: &mut dyn ParticleSink) {
        if self.interval_ticks != 0 && !tick.is_multiple_of(u64::from(self.interval_ticks)) {
            return;
        }
        for selection in self.active.values() {
            for point in edge_points(selection, 0.5) {
                sink.particle(SELECTION_PARTICLE, point);
            }
        }
    }
}

/// Points along a line from `from` to `to`, `spacing` apart, both ends included.
pub fn line_points(from: Vec3, to: Vec3, spacing: f32) -> Vec<Vec3> {
    let spacing = spacing.max(0.05);
    let length = from.distance(to);
    let steps = (length / spacing).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|step| {
            let t = step as f32 / steps as f32;
            from.lerp(to, t)
        })
        .collect()
}

/// The points of the twelve selection edges, at most `spacing` blocks apart.
pub fn edge_points(selection: &CuboidSelection, spacing: f32) -> Vec<Vec3> {
    let min = selection.min().as_vec3();
    let max = selection.max().as_vec3() + Vec3::ONE;
    let corners = [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(max.x, max.y, max.z),
        Vec3::new(min.x, max.y, max.z),
    ];
    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let mut points = Vec::new();
    for (from, to) in EDGES {
        points.extend(line_points(corners[from], corners[to], spacing));
    }
    points
}

/// The particle positions of a single-block selection, for tests.
pub fn cube_points(origin: IVec3) -> Vec<Vec3> {
    edge_points(&CuboidSelection::new("test", origin, origin), 1.0)
}
