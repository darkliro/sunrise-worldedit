# Expression engine — paused/completed report

Status: **done** (completed before the pause request).

Files:
- `crates/sunrise-worldedit/src/model/expression.rs`
- `crates/sunrise-worldedit/tests/expression_model.rs` (18 tests)

Implemented: in-tree Pratt parser/interpreter with numbers/strings/bools,
x/y/z and named variables, assignment, arithmetic/comparison/logical/ternary,
comma sequences, comments, vectors, WorldEdit-style math functions, deterministic
RNG, step/depth/output/deadline limits and typed errors.

Tests: `cargo test -p sunrise-worldedit --test expression_model` → 18 passed.

Deliberately not implemented yet: statements (`if`/loops/blocks), bitwise
operators, `swap`/`rotate`, noise (`perlin`/`voronoi`), `query`/buffers, and
command integration. `//calc`, `//generate`, `//deform` remain to be wired.
