# Rotation/state parity — paused/completed report

Status: **done** (completed before the pause request).

Files:
- `crates/sunrise-worldedit/src/pattern.rs`
- `crates/sunrise-worldedit/tests/rotation_parity.rs` (16 tests)

Implemented: a single ordered `PropertyRule` registry (`BlockMatch` + `RuleKind`),
signed axis-permutation transforms for Y/X/Z and six mirrors, correct handling for
facing/axis/orientation/rotation/shape/rail/stair/chest/hinge/half/
vertical_direction/cardinal multi-face keys, and a fallback for direction-like
modded properties.

Tests: `rotation_parity` 16, `rotation` 10, `clipboard` 13, `pattern` 10 pass.

Deliberately preserved (documented in code): open/waterlogged/powered/extended/
triggered/occupied/conditional/in_wall/lit/locked/delay/distance/hatch/tilt/
thickness/attachment/face/hanging/part, sign `rotation` under X/Z rotations.
