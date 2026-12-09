# Parity ledger/checker — paused/completed report

Status: **done** (completed before the pause request).

Files:
- `crates/sunrise-worldedit/PARITY_LEDGER.toml` (188 rows)
- `crates/sunrise-worldedit/parity/categories.toml`, `parity/README.md`
- `tools/worldedit/parity_check.py`

The checker validates 188 topics, unique ids, registry agreement, per-category
score and `done`-without-tests. Initial dashboard: 15 done, 20 partial, 153
todo; score 13.3% with partial=0.5 (raw presence 18.6%). Works with the command
registry.

Remaining: update rows as new command families land; the registry now has 59+
commands, so several ledger rows are still `todo` despite implemented handlers.
