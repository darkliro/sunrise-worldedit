//! Shape-aware selections: `//sel`, `iter`, `contains`, `volume` and the
//! commands that still require a cuboid.

mod common;

use glam::{IVec3, Vec3};
use sunrise_worldedit::*;

fn service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    (WorldEditService::new(dir.path()), dir)
}

fn exec(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> Result<CommandResponse> {
    let mut sink: Vec<String> = Vec::new();
    let result = service.execute("alice", command, &AllowAll, world, &mut sink);
    result.map(|mut response| {
        response.messages.extend(sink);
        response
    })
}

fn text(response: &CommandResponse) -> String {
    response.messages.join("\n")
}

#[test]
fn cuboid_keeps_every_position_in_bounds() {
    let selection = common::selection(IVec3::ZERO, IVec3::new(2, 2, 2));
    assert_eq!(selection.shape, SelectionShape::Cuboid);
    assert_eq!(selection.volume(), 27);
    assert_eq!(selection.iter().count(), 27);
    assert!(selection.contains(IVec3::new(2, 2, 2)));
    assert!(!selection.contains(IVec3::new(3, 0, 0)));
}

#[test]
fn sphere_filters_corners_of_its_bounding_box() {
    let selection =
        common::selection(IVec3::ZERO, IVec3::new(4, 4, 4)).with_shape(SelectionShape::Sphere);
    assert_eq!(selection.volume(), 81);
    assert_eq!(selection.iter().count(), 81);
    assert!(selection.contains(IVec3::new(2, 2, 2)));
    assert!(selection.contains(IVec3::new(2, 4, 2)));
    assert!(!selection.contains(IVec3::new(0, 0, 0)));
}

#[test]
fn cylinder_filters_y_columns_to_a_disc() {
    let selection =
        common::selection(IVec3::ZERO, IVec3::new(4, 4, 4)).with_shape(SelectionShape::Cylinder);
    assert_eq!(selection.volume(), 105);
    assert_eq!(selection.iter().count(), 105);
    assert!(selection.contains(IVec3::new(0, 0, 2)));
    assert!(!selection.contains(IVec3::new(0, 0, 0)));
}

#[test]
fn cylinder_radius_ignores_height() {
    let selection =
        common::selection(IVec3::ZERO, IVec3::new(4, 2, 4)).with_shape(SelectionShape::Cylinder);
    // 21 horizontal positions in the 5x5 disc, times 3 layers.
    assert_eq!(selection.volume(), 63);
    assert!(selection.contains(IVec3::new(0, 0, 2)));
    assert!(!selection.contains(IVec3::new(0, 0, 0)));
}

#[test]
fn sel_sets_the_shape_for_later_corners() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    let message = text(&exec(&mut service, &mut world, "//sel sphere").expect("//sel sphere"));
    assert!(message.contains("sphere"), "message was {message:?}");

    exec(&mut service, &mut world, "//pos1 0,0,0").expect("pos1");
    exec(&mut service, &mut world, "//pos2 2,2,2").expect("pos2");

    let selection = service.selection("alice").expect("selection");
    assert_eq!(selection.shape, SelectionShape::Sphere);
    // A 3x3x3 sphere drops only its eight corners under this radius rule.
    assert_eq!(selection.volume(), 19);
}

#[test]
fn sel_reports_the_current_shape() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    service.set_selection("alice", common::selection(IVec3::ZERO, IVec3::new(4, 4, 4)));

    exec(&mut service, &mut world, "//sel cylinder").expect("//sel cylinder");
    let message = text(&exec(&mut service, &mut world, "//sel").expect("//sel"));
    assert!(message.contains("cylinder"), "message was {message:?}");
    assert!(
        message.contains("105"),
        "message should report the shape volume: {message:?}"
    );

    assert!(exec(&mut service, &mut world, "//sel pyramid").is_err());
}

#[test]
fn sphere_selection_supports_set_and_copy() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection =
        common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)).with_shape(SelectionShape::Sphere);
    common::fill_air(
        &mut world,
        &common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)),
    );
    service.set_selection("alice", selection);

    exec(&mut service, &mut world, "//set stone").expect("//set");
    assert!(common::is_filled(&world, IVec3::new(1, 1, 1)));
    assert!(!common::is_filled(&world, IVec3::new(0, 0, 0)));

    exec(&mut service, &mut world, "//copy").expect("//copy");
    assert!(service.sessions.clipboard("alice").is_some());
}

#[test]
fn cuboid_only_commands_reject_a_sphere() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    common::fill_air(
        &mut world,
        &common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)),
    );
    service.set_selection(
        "alice",
        common::selection(IVec3::ZERO, IVec3::new(2, 2, 2)).with_shape(SelectionShape::Sphere),
    );

    for command in [
        "//walls stone",
        "//faces stone",
        "//outline stone",
        "//hollow stone",
        "//overlay stone",
        "//stack 1 north",
        "//move 1 north",
    ] {
        assert!(
            exec(&mut service, &mut world, command).is_err(),
            "{command} should reject a sphere selection"
        );
    }
}

// Keep the `Vec3` import used when the particle sink is exercised by callers.
#[allow(dead_code)]
struct NullParticles;

impl ParticleSink for NullParticles {
    fn particle(&mut self, _kind: &str, _pos: Vec3) {}
}
