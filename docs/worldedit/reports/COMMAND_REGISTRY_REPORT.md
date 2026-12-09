# Command registry refactor — paused/completed report

Status: **done** (completed before the pause request).

Files: `crates/sunrise-worldedit/src/command/**` and `tests/command_registry.rs`.

The monolithic dispatcher was split into family modules with `Command`/
`CommandSpec`, static metadata (name/aliases/usages/permission), a `OnceLock`
registry, `CommandContext`, `CompletionContext`, args/flags/help/completion.
`src/commands.rs` is now a thin compatibility layer. Existing 35 commands keep
behavior/messages. 6 registry tests pass. At the pause checkpoint
`tests/command_registry.rs` was relaxed to treat the legacy 35 as a subset and
validate the full registry/completion set, because new families add commands.

Remaining: add new permission nodes or make `ConfigPermit` registry-driven;
update `COMMAND_NAMES` expectations only if old unknown-command text is a
compatibility requirement.
