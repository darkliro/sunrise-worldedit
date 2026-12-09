# Config/permissions expansion — paused/completed report

Status: **done** (completed before the pause request).

Files:
- `crates/sunrise-worldedit/src/config.rs`
- `crates/sunrise-worldedit/tests/config_parity.rs` (6 tests)

Added serde-defaulted fields: `max_entities`, `snapshot_dir`, `snapshot_limit`,
`chunk_load_timeout_ticks`, `section_batching`, `cui`, `scripting`,
`script_timeout_ms`, `allowed_blocks`, `disallowed_blocks`, `default_selector`,
`protection`. Added `capabilities()` and `block_allowed()` (wildcards, namespace
normalization, deny precedence). Old TOML remains compatible; selectors/timeouts
are validated/clamped.

Tests: `command`-independent config suite 6 passed; full suite green at pause.

Remaining: wire config into adapter capabilities/timeouts and add new command
permission nodes to `PERMISSIONS` or registry-driven config checks.
