//! Unit tests for the selection-shape foundation in `model::region`.

use glam::{IVec3, Vec3};
use sunrise_worldedit::model::region::{
    ConvexPolyhedronRegion, CuboidRegion, CylinderRegion, Direction, EllipsoidRegion, ExtendRegion,
    MultiRegion, PolygonRegion, Region, RegionError, RegionKind, RegionOptions, RegionShape,
    SphereRegion,
};
use sunrise_worldedit::{CuboidSelection, SelectionShape};

fn assert_volume_matches_iter(region: &impl Region) {
    assert_eq!(
        region.volume(),
        region.iter().count() as u64,
        "volume must equal the number of iterated blocks"
    );
}

#[test]
fn selector_names_parse_with_worldedit_aliases() {
    let cases = [
        ("cuboid", RegionShape::Cuboid),
        ("C", RegionShape::Cuboid),
        ("sphere", RegionShape::Sphere),
        ("s", RegionShape::Sphere),
        ("ellipsoid", RegionShape::Ellipsoid),
        ("ellipse", RegionShape::Ellipsoid),
        ("cylinder", RegionShape::Cylinder),
        ("cyl", RegionShape::Cylinder),
        ("convex", RegionShape::Convex),
        ("polyhedron", RegionShape::Convex),
        ("poly", RegionShape::Polygon),
        ("polygon", RegionShape::Polygon),
        ("extend", RegionShape::Extend),
        ("  EXT  ", RegionShape::Extend),
    ];
    for (name, expected) in cases {
        assert_eq!(RegionShape::parse(name), Ok(expected), "selector {name:?}");
    }

    assert_eq!(
        RegionShape::parse("pyramid"),
        Err(RegionError::UnknownSelector("pyramid".to_owned()))
    );
    assert_eq!(
        RegionKind::parse_selector("pyramid"),
        Err(RegionError::UnknownSelector("pyramid".to_owned()))
    );
}

#[test]
fn parse_selector_builds_a_unit_region_of_the_requested_kind() {
    for shape in [
        RegionShape::Cuboid,
        RegionShape::Sphere,
        RegionShape::Ellipsoid,
        RegionShape::Cylinder,
        RegionShape::Convex,
        RegionShape::Polygon,
        RegionShape::Extend,
    ] {
        let region = RegionKind::parse_selector(shape.canonical_name()).expect("selector");
        assert_eq!(region.shape(), Some(shape));
        assert_eq!(region.volume(), 1, "{shape:?} unit region");
        assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::ZERO));
    }
}

#[test]
fn cuboid_region_round_trips_from_cuboid_selection() {
    let selection = CuboidSelection::new("world", IVec3::new(4, -2, 7), IVec3::new(-1, 3, 5));
    let region = CuboidRegion::from(&selection);
    assert_eq!(
        region.bounds(),
        (IVec3::new(-1, -2, 5), IVec3::new(4, 3, 7))
    );
    assert_eq!(region.volume(), 6 * 6 * 3);

    let back = region.to_selection("world");
    assert_eq!(back.min(), selection.min());
    assert_eq!(back.max(), selection.max());
    assert_eq!(back.volume(), region.volume());
    assert_eq!(back.shape, SelectionShape::Cuboid);
}

#[test]
fn from_selection_respects_the_legacy_shape_tag() {
    let sphere = CuboidSelection::new("world", IVec3::ZERO, IVec3::new(2, 2, 2))
        .with_shape(SelectionShape::Sphere);
    let region = RegionKind::from_selection(&sphere);
    assert_eq!(region.shape(), Some(RegionShape::Sphere));
    assert_eq!(region.volume(), 19);

    let cylinder = CuboidSelection::new("world", IVec3::ZERO, IVec3::new(2, 2, 2))
        .with_shape(SelectionShape::Cylinder);
    let region = RegionKind::from_selection(&cylinder);
    assert_eq!(region.shape(), Some(RegionShape::Cylinder));
    assert_eq!(region.volume(), 27);
}

#[test]
fn cuboid_contains_and_iterates_in_deterministic_order() {
    let region = CuboidRegion::new(IVec3::new(1, 0, 0), IVec3::new(0, 0, 1));
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(1, 0, 1)));
    assert_eq!(region.volume(), 4);
    assert!(region.contains(IVec3::ZERO));
    assert!(region.contains(IVec3::new(1, 0, 1)));
    assert!(!region.contains(IVec3::new(2, 0, 0)));

    let order: Vec<_> = region.iter().collect();
    assert_eq!(
        order,
        vec![
            IVec3::new(0, 0, 0),
            IVec3::new(1, 0, 0),
            IVec3::new(0, 0, 1),
            IVec3::new(1, 0, 1),
        ],
        "x fastest, then z, then y"
    );
    assert_volume_matches_iter(&region);
}

#[test]
fn sphere_filters_corners_but_keeps_faces_and_edges() {
    let region = SphereRegion::from_corners(IVec3::ZERO, IVec3::new(2, 2, 2));
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(2, 2, 2)));
    assert_eq!(region.volume(), 19);
    assert!(region.contains(IVec3::new(1, 1, 1)), "centre");
    assert!(region.contains(IVec3::new(0, 1, 1)), "face");
    assert!(region.contains(IVec3::new(0, 0, 1)), "edge");
    assert!(!region.contains(IVec3::new(0, 0, 0)), "corner");
    assert_volume_matches_iter(&region);
}

#[test]
fn ellipsoid_uses_independent_radii() {
    let region = EllipsoidRegion::from_corners(IVec3::ZERO, IVec3::new(4, 2, 2));
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(4, 2, 2)));
    assert!(region.contains(IVec3::new(4, 1, 1)), "long x axis");
    assert!(!region.contains(IVec3::new(0, 0, 0)), "corner");
    assert!(region.contains(IVec3::new(2, 0, 1)), "short y axis");
    assert!(!region.contains(IVec3::new(4, 2, 0)), "x/y/z corner");
    assert_volume_matches_iter(&region);

    let custom = EllipsoidRegion::new(Vec3::ZERO, Vec3::new(2.0, 1.0, 1.0)).expect("ellipsoid");
    assert!(custom.contains(IVec3::new(2, 0, 0)));
    assert!(custom.contains(IVec3::new(0, 1, 0)));
    assert!(!custom.contains(IVec3::new(2, 1, 0)));
    assert_volume_matches_iter(&custom);
}

#[test]
fn cylinder_uses_a_disc_per_layer_over_its_height() {
    let region = CylinderRegion::from_corners(IVec3::ZERO, IVec3::new(2, 2, 2));
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(2, 2, 2)));
    assert_eq!(region.volume(), 27, "3x3 disc at every y");
    assert!(region.contains(IVec3::new(0, 0, 0)));
    assert!(region.contains(IVec3::new(1, 2, 1)));
    assert!(!region.contains(IVec3::new(0, 3, 0)));
    assert_volume_matches_iter(&region);

    let tall = CylinderRegion::new(Vec3::new(0.0, 0.0, 0.0), 0.5, -1, 3).expect("cylinder");
    assert_eq!(tall.bounds(), (IVec3::new(0, -1, 0), IVec3::new(0, 3, 0)));
    assert_eq!(tall.volume(), 5);
    assert_volume_matches_iter(&tall);
}

#[test]
fn convex_hull_contains_boundary_and_rejects_outside_points() {
    // Tetrahedron x >= 0, y >= 0, z >= 0, x + y + z <= 2.
    let vertices = vec![
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::new(0.0, 0.0, 2.0),
    ];
    let region = ConvexPolyhedronRegion::new(vertices.clone()).expect("tetrahedron");
    assert_eq!(region.vertices().len(), 4);
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(2, 2, 2)));
    assert!(region.contains(IVec3::ZERO), "vertex");
    assert!(region.contains(IVec3::new(1, 0, 0)), "edge");
    assert!(region.contains(IVec3::new(1, 1, 0)), "face");
    assert!(!region.contains(IVec3::new(1, 1, 1)), "outside");
    assert!(!region.contains(IVec3::new(2, 2, 0)), "outside corner");
    // Non-negative triples with x + y + z <= 2.
    assert_eq!(region.volume(), 10);
    assert_volume_matches_iter(&region);

    let box_region = ConvexPolyhedronRegion::from_corners(IVec3::ZERO, IVec3::new(2, 2, 2));
    assert_eq!(box_region.volume(), 27);
    assert!(box_region.contains(IVec3::new(2, 2, 2)));
    assert_volume_matches_iter(&box_region);
}

#[test]
fn convex_coplanar_polygon_is_still_bounded() {
    let region = ConvexPolyhedronRegion::new(vec![
        Vec3::new(0.0, 3.0, 0.0),
        Vec3::new(2.0, 3.0, 0.0),
        Vec3::new(2.0, 3.0, 2.0),
        Vec3::new(0.0, 3.0, 2.0),
    ])
    .expect("flat polygon");
    assert!(region.contains(IVec3::new(0, 3, 0)), "edge");
    assert!(region.contains(IVec3::new(1, 3, 1)), "inside");
    assert!(!region.contains(IVec3::new(3, 3, 1)), "outside");
    assert!(!region.contains(IVec3::new(1, 4, 1)), "off the plane");
    assert_eq!(region.volume(), 9);
}

#[test]
fn polygon_includes_edges_and_vertices() {
    let region = PolygonRegion::new(vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)], 0, 1)
        .expect("polygon");
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(2, 1, 2)));
    assert_eq!(region.volume(), 3 * 3 * 2);
    assert!(region.contains(IVec3::new(0, 0, 0)), "vertex");
    assert!(region.contains(IVec3::new(1, 0, 0)), "edge");
    assert!(region.contains(IVec3::new(2, 1, 2)), "opposite vertex");
    assert!(region.contains(IVec3::new(1, 0, 1)), "inside");
    assert!(!region.contains(IVec3::new(3, 0, 1)), "outside x");
    assert!(!region.contains(IVec3::new(1, 2, 1)), "outside y");
    assert_volume_matches_iter(&region);
}

#[test]
fn extend_is_the_explicit_box_over_all_points() {
    let region = ExtendRegion::new(vec![
        IVec3::new(0, 0, 0),
        IVec3::new(2, 2, 2),
        IVec3::new(1, 1, 1),
    ])
    .expect("extend");
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(2, 2, 2)));
    assert_eq!(region.volume(), 27);
    assert!(region.contains(IVec3::new(0, 2, 0)));
    assert!(!region.contains(IVec3::new(3, 0, 0)));

    let mut grown = region.clone();
    grown.push(IVec3::new(4, 0, 0));
    assert_eq!(grown.bounds(), (IVec3::ZERO, IVec3::new(4, 2, 2)));
    assert_eq!(grown.volume(), 5 * 3 * 3);
}

#[test]
fn multi_region_is_the_union_of_its_parts() {
    let left = RegionKind::Cuboid(CuboidRegion::new(IVec3::ZERO, IVec3::ZERO));
    let right = RegionKind::Cuboid(CuboidRegion::new(IVec3::new(2, 0, 0), IVec3::new(2, 0, 0)));
    let region = MultiRegion::new(vec![left, right]);
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(2, 0, 0)));
    assert_eq!(region.volume(), 2);
    assert!(region.contains(IVec3::ZERO));
    assert!(region.contains(IVec3::new(2, 0, 0)));
    assert!(!region.contains(IVec3::new(1, 0, 0)));
    assert_volume_matches_iter(&region);
}

#[test]
fn degenerate_single_block_selections_work_for_every_shape() {
    let corner = IVec3::new(3, -4, 5);
    for shape in [
        RegionShape::Cuboid,
        RegionShape::Sphere,
        RegionShape::Ellipsoid,
        RegionShape::Cylinder,
        RegionShape::Convex,
        RegionShape::Polygon,
        RegionShape::Extend,
    ] {
        let region = RegionKind::from_corners(shape, corner, corner);
        assert_eq!(region.bounds(), (corner, corner), "{shape:?}");
        assert_eq!(region.volume(), 1, "{shape:?}");
        assert!(region.contains(corner), "{shape:?}");
        assert_eq!(region.iter().collect::<Vec<_>>(), vec![corner], "{shape:?}");
    }
}

#[test]
fn cuboid_expand_and_contract_match_the_existing_math() {
    let mut region = CuboidRegion::new(IVec3::ZERO, IVec3::new(2, 2, 2));

    region.expand(1, None);
    assert_eq!(region.bounds(), (IVec3::splat(-1), IVec3::splat(3)));
    assert_eq!(region.volume(), 125);

    region.contract(2, None);
    assert_eq!(region.bounds(), (IVec3::splat(1), IVec3::splat(1)));
    assert_eq!(region.volume(), 1);

    let mut directional = CuboidRegion::new(IVec3::ZERO, IVec3::new(2, 2, 2));
    directional.expand(2, Some(Direction::East));
    assert_eq!(directional.bounds(), (IVec3::ZERO, IVec3::new(4, 2, 2)));
    directional.contract(1, Some(Direction::East));
    assert_eq!(directional.bounds(), (IVec3::ZERO, IVec3::new(3, 2, 2)));

    directional.expand(1, Some(Direction::North));
    assert_eq!(
        directional.bounds(),
        (IVec3::new(0, 0, -1), IVec3::new(3, 2, 2))
    );

    // Contracting below one block clamps to the minimum inclusive size.
    directional.contract(99, None);
    assert_eq!(
        directional.bounds(),
        (IVec3::new(1, 1, 0), IVec3::new(2, 1, 1))
    );
}

#[test]
fn sphere_and_cylinder_expand_rebuild_from_their_bounds() {
    let mut sphere = SphereRegion::from_corners(IVec3::ZERO, IVec3::new(2, 2, 2));
    sphere.expand(1, None);
    assert_eq!(sphere.bounds(), (IVec3::splat(-1), IVec3::splat(3)));
    assert!(sphere.contains(IVec3::splat(1)));
    assert_volume_matches_iter(&sphere);

    sphere.contract(1, None);
    assert_eq!(sphere.bounds(), (IVec3::ZERO, IVec3::new(2, 2, 2)));
    assert_eq!(sphere.volume(), 19);

    let mut cylinder = CylinderRegion::from_corners(IVec3::ZERO, IVec3::new(2, 2, 2));
    cylinder.expand(1, Some(Direction::Up));
    assert_eq!(cylinder.bounds(), (IVec3::ZERO, IVec3::new(2, 3, 2)));
    assert_eq!(cylinder.volume(), 36);
}

#[test]
fn polygon_expand_grows_the_extrusion_and_outline() {
    let mut region = PolygonRegion::new(vec![(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0)], 0, 1)
        .expect("polygon");
    region.expand(1, None);
    assert_eq!(region.bounds(), (IVec3::splat(-1), IVec3::new(3, 2, 3)));
    assert!(region.contains(IVec3::new(-1, 0, -1)));
    assert!(region.contains(IVec3::new(3, 2, 3)));

    region.contract(1, None);
    assert_eq!(region.bounds(), (IVec3::ZERO, IVec3::new(2, 1, 2)));
    assert_eq!(region.volume(), 18);
}

#[test]
fn from_corners_with_honours_shape_overrides() {
    let region = RegionKind::from_corners_with(
        RegionShape::Sphere,
        IVec3::ZERO,
        IVec3::ZERO,
        RegionOptions {
            radii: Some(Vec3::ZERO),
            center: Some(Vec3::splat(5.0)),
            ..RegionOptions::default()
        },
    )
    .expect("custom sphere");
    assert_eq!(region.bounds(), (IVec3::splat(5), IVec3::splat(5)));
    assert_eq!(region.volume(), 1);

    let cylinder = RegionKind::from_corners_with(
        RegionShape::Cylinder,
        IVec3::ZERO,
        IVec3::new(2, 2, 2),
        RegionOptions {
            radii: Some(Vec3::new(0.0, 0.0, 0.0)),
            center: Some(Vec3::new(1.0, 0.0, 1.0)),
            vertical: Some((10, 12)),
            ..RegionOptions::default()
        },
    )
    .expect("custom cylinder");
    assert_eq!(
        cylinder.bounds(),
        (IVec3::new(1, 10, 1), IVec3::new(1, 12, 1))
    );
    assert_eq!(cylinder.volume(), 3);

    let invalid = RegionKind::from_corners_with(
        RegionShape::Ellipsoid,
        IVec3::ZERO,
        IVec3::ZERO,
        RegionOptions {
            radii: Some(Vec3::new(-1.0, 1.0, 1.0)),
            ..RegionOptions::default()
        },
    );
    assert!(matches!(invalid, Err(RegionError::InvalidParameter(_))));
}

#[test]
fn invalid_parameters_are_typed_errors() {
    assert!(matches!(
        SphereRegion::new(Vec3::ZERO, -1.0),
        Err(RegionError::InvalidParameter(_))
    ));
    assert!(matches!(
        EllipsoidRegion::new(Vec3::ZERO, Vec3::ZERO),
        Err(RegionError::InvalidParameter(_))
    ));
    assert!(matches!(
        ConvexPolyhedronRegion::new(Vec::new()),
        Err(RegionError::InvalidParameter(_))
    ));
    assert!(matches!(
        PolygonRegion::new(Vec::new(), 0, 0),
        Err(RegionError::InvalidParameter(_))
    ));
    assert!(matches!(
        ExtendRegion::new(Vec::new()),
        Err(RegionError::InvalidParameter(_))
    ));
}
