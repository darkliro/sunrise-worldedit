# Parity fixture harness — paused/completed report

Status: **done** (completed before the pause request).

Files:
- `crates/sunrise-worldedit/tests/parity_fixtures.rs`
- `crates/sunrise-worldedit/parity/fixtures/*.toml` (27 fixtures)
- `crates/sunrise-worldedit/parity/README.md`

The runner loads all TOML fixtures, executes commands through
`WorldEditService` + `MemoryWorld`, and asserts final blocks, selection,
clipboard, history, pending queue, messages and errors with clear failure
context. Covers origin paste, rotate/flip, hollow, masks, stack/move, limits,
queue, history world guard, schematics and selection shapes.

Tests: `cargo test -p sunrise-worldedit --test parity_fixtures` → 1 harness test,
all 27 fixtures pass. At the pause checkpoint the full crate suite was 369
passed / 0 failed after fixing clippy in this file.
