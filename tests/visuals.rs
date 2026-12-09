//! Selection particles, the wand and the clipper.

mod common;

use glam::{IVec3, Vec3};
use sunrise_worldedit::visuals::SELECTION_PARTICLE;
use sunrise_worldedit::*;

#[derive(Default)]
struct ParticleLog {
    particles: Vec<(String, Vec3)>,
}

impl ParticleSink for ParticleLog {
    fn particle(&mut self, kind: &str, pos: Vec3) {
        self.particles.push((kind.to_owned(), pos));
    }
}

#[test]
fn edge_points_cover_all_twelve_edges() {
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    let points = edge_points(&selection, 0.5);
    assert!(!points.is_empty(), "a selection has visible edges");

    for point in &points {
        // The box is [min, max + 1] on every axis.
        assert!(point.x >= 0.0 && point.x <= 3.0, "x out of box: {point}");
        assert!(point.y >= 0.0 && point.y <= 3.0, "y out of box: {point}");
        assert!(point.z >= 0.0 && point.z <= 3.0, "z out of box: {point}");
    }

    // All eight corners of the box are drawn.
    for x in [0.0f32, 3.0] {
        for y in [0.0f32, 3.0] {
            for z in [0.0f32, 3.0] {
                let corner = Vec3::new(x, y, z);
                assert!(
                    points.iter().any(|p| p.distance(corner) < 1e-4),
                    "corner {corner} missing from the outline"
                );
            }
        }
    }
}

#[test]
fn visualizer_ticks_only_on_the_interval() {
    let mut visuals = SelectionVisualizer::new(8);
    visuals.set("alice", common::selection(IVec3::ZERO, IVec3::new(1, 1, 1)));

    let mut early = ParticleLog::default();
    visuals.tick(1, &mut early);
    assert!(early.particles.is_empty(), "no redraw before the interval");

    let mut on_interval = ParticleLog::default();
    visuals.tick(8, &mut on_interval);
    assert!(!on_interval.particles.is_empty(), "redraw on the interval");
    assert!(
        on_interval
            .particles
            .iter()
            .all(|(kind, _)| kind == SELECTION_PARTICLE),
        "the vanilla end-rod particle is used"
    );

    let mut next = ParticleLog::default();
    visuals.tick(9, &mut next);
    assert!(next.particles.is_empty(), "no redraw between intervals");
}

#[test]
fn removing_a_player_stops_their_particles() {
    let mut visuals = SelectionVisualizer::default();
    visuals.set("alice", common::selection(IVec3::ZERO, IVec3::new(0, 0, 0)));
    assert!(visuals.selection("alice").is_some());
    visuals.remove("alice");
    assert!(visuals.selection("alice").is_none());

    let mut log = ParticleLog::default();
    visuals.tick(0, &mut log);
    assert!(log.particles.is_empty());
}

#[test]
fn wand_left_and_right_clicks_set_positions() {
    let mut wand = WandState::new();
    let pos1 = IVec3::new(1, 2, 3);
    let pos2 = IVec3::new(4, 5, 6);

    assert_eq!(
        wand.click(ClickButton::Left, pos1, false, 10),
        WandAction::SetPos1(pos1)
    );
    assert_eq!(wand.last_pos, Some(pos1));
    assert_eq!(wand.last_click_tick, 10);

    assert_eq!(
        wand.click(ClickButton::Right, pos2, false, 11),
        WandAction::SetPos2(pos2)
    );
    assert_eq!(wand.last_pos, Some(pos2));
}

#[test]
fn wand_item_matches_namespaced_and_bare_ids() {
    let wand = WandState::new();
    assert!(wand.is_wand_item("minecraft:wooden_axe"));
    assert!(wand.is_wand_item("wooden_axe"));
    assert!(!wand.is_wand_item("minecraft:stone_axe"));
    assert!(!wand.is_wand_item("stick"));
}

#[test]
fn clipper_whole_chunk_click_selects_the_sixteen_by_sixteen_column() {
    let mut clipper = Clipper::new();
    clipper.set_corner(IVec3::new(5, 70, 5), false, true);
    assert_eq!(clipper.chunk, Some((0, 0)));

    let selection = clipper.selection("solo:world").expect("chunk selection");
    let size = selection.size();
    assert_eq!(size.x, 16);
    assert_eq!(size.z, 16);
    assert_eq!(selection.min().x, 0);
    assert_eq!(selection.min().z, 0);

    // A position in the next chunk along both axes.
    clipper.set_corner(IVec3::new(17, 70, -1), false, true);
    assert_eq!(clipper.chunk, Some((1, -1)));

    clipper.clear();
    assert!(clipper.chunk.is_none());
    assert!(clipper.selection("solo:world").is_err());
}

#[test]
fn clipper_two_corners_need_both_clicks() {
    let mut clipper = Clipper::new();
    clipper.set_corner(IVec3::new(1, 2, 3), false, false);
    assert!(
        clipper.selection("solo:world").is_err(),
        "one corner is not enough"
    );

    clipper.set_corner(IVec3::new(4, 5, 6), true, false);
    let selection = clipper.selection("solo:world").expect("both corners");
    assert_eq!(selection.min(), IVec3::new(1, 2, 3));
    assert_eq!(selection.max(), IVec3::new(4, 5, 6));
}
