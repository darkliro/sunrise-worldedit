# Region model — paused/completed report

Status: **done** (completed before the pause request; no separate worker report existed).

Files:
- `crates/sunrise-worldedit/src/model/region.rs`
- `crates/sunrise-worldedit/tests/region_model.rs` (19 tests)

Implemented: `Region` trait, `RegionKind`/`RegionShape`/`Direction`, cuboid,
sphere, ellipsoid, cylinder, convex polyhedron, extruded polygon, extend box,
multi-region union, deterministic x-fastest iter, expand/contract, selector
parsing and aliases. `RegionKind::from_selection` bridges the legacy
`CuboidSelection`; `CuboidRegion::to_selection` writes back.

Tests: `cargo test -p sunrise-worldedit --test region_model` → 19 passed.

Deferred: exact WorldEdit convex/polyhedron epsilon and face-winding semantics;
directional expand/contract for polygon/convex scales symmetrically. Integration
still needed in `//sel`/`command/selection.rs` for the extra shapes.
