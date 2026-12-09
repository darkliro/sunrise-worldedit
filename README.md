# sunrise-worldedit

A first-party, protocol-independent WorldEdit-parity engine for Sunrise.

This is a dedicated repository for the `sunrise-worldedit` crate and its
WorldEdit 7.4 parity work. It is extracted from the Sunrise workspace; the
`Cargo.toml` pins `sunrise-core` and `sunrise-world` to the upstream Sunrise
commit this crate was developed against.

Start with:

- `MASTERPLAN.md` — phases, work packages, parallelization and targets.
- `PARITY_AUDIT.md` — dated percentage audit against WorldEdit 7.4.
- `PARITY_LEDGER.toml` — 188 documented command topics and their status.
- `HANDOFF.md` — paused checkpoint, worker reports and next actions.
- `docs/worldedit/reports/` — per-worker handoff reports.
- `T3_handoff/WORLDEDIT_PARITY_HANDOFF.md` — the T3 handoff copy.

Validation:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
python3 tools/parity_check.py
```
