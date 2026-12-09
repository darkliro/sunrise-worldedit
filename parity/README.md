# WorldEdit parity fixtures

`parity/fixtures/*.toml` is the source of truth for WorldEdit's observable
behaviour: final blocks, selection, clipboard and history. `tests/parity_fixtures.rs`
loads every fixture, runs it through `WorldEditService` against a fresh
`MemoryWorld`, and compares the result.

Adding a case is data-only: add a `.toml` file here and run

```sh
cargo test -p sunrise-worldedit --test parity_fixtures
```

The runner sorts files by name, creates a fresh temporary module directory per
fixture, and reports the fixture file, step and coordinate of every mismatch.
Nothing about a fixture depends on wall-clock time, randomness, or another
fixture.

## Format

```toml
name = "origin_paste_restores_source"          # required, used in failures
description = "What this pins and why."        # required
world = "test:world"                           # optional, default test:world
player_position = [5, 64, 5]                   # optional //pos defaults and paste anchor
facing = 0.0                                   # optional yaw for direction-less commands

# Optional inclusive box seeded with minecraft:air. MemoryWorld returns None for
# cells it has never seen, while a live server returns air, so fixtures that
# edit empty space must declare the area they operate in.
air_min = [0, 64, 0]
air_max = [2, 66, 2]

[[blocks]]                                     # initial non-air blocks
pos = [10, 64, 10]
state = "minecraft:stone"                      # canonical state string

[[steps]]
run = "//pos1 0,64,0"                          # command line
messages = ["Position 1 set to (0, 64, 0)"]    # optional substrings in its feedback
blocks_changed = 0                             # optional exact CommandResponse count
error = "selection volume 27 exceeds"          # optional expected error substring

[[steps]]
position = [20, 64, 20]                        # optional position before the step
run = "//paste -s"

[[steps]]
tick = 2                                       # advance queued edits two ticks
# a step has either `run` or `tick`, never both
```

### Expectations

All expectation sections are optional; only what is present is checked.

```toml
[expect]                     # table-level scalars must come first
pending = 0                  # jobs left in the per-tick queue

[expect.selection]
min = [0, 64, 0]
max = [2, 66, 2]
shape = "cuboid"             # cuboid | sphere | cylinder
volume = 27
world = "test:world"

[expect.clipboard]
origin = [5, 64, 5]          # placement anchor recorded by //copy
source_min = [10, 64, 10]    # world minimum of the copied region
size = [2, 1, 1]
world = "test:world"

[[expect.clipboard.cells]]   # clipboard-relative coordinates
pos = [0, 0, 0]
state = "minecraft:stone"

[expect.history]
undo = 1
redo = 0

messages = ["Fast mode enabled"]   # substrings anywhere in the whole run

[[expect.blocks]]            # exact final state; absent cells count as air
pos = [25, 64, 25]
state = "minecraft:stone"
```

## Conventions

- **One behaviour per fixture.** Keep block boxes small; use `air_min`/`air_max`
  only as large as the commands need.
- **Assert final state, not just success.** Give at least the blocks whose
  position or state would catch a semantic regression.
- **Pin messages that are part of the contract**, especially counts
  (`"19 blocks changed"`) and errors. Do not pin incidental punctuation unless
  the exact wording matters.
- **Use canonical states** in `[[expect.blocks]]` and `[[expect.clipboard.cells]]`
  (`minecraft:oak_stairs[facing=east,half=bottom]`, properties alphabetically
  sorted by the engine). Initial `[[blocks]]` are stored verbatim.
- **History is per player and per world.** The runner uses player `alice`; a
  step can set `world = "test:other"` to exercise the world guard without
  changing the fixture's default world.
- **Queued edits are intentional.** A command over the 8192-block budget returns
  `Queued N blocks`; add a `tick = N` step and assert `expect.pending = 0`.
  `//fast` makes the same edit synchronous.
- **Entities and biomes** are not represented yet; fixtures that need them stay
  out of this harness until the clipboard/history model gains those fields.

## Covered high-risk families

Current fixtures cover origin and relative paste, paste air/mask filtering,
rotate/flip, hollow thickness 1 and 2, mask precedence, walls/outline/overlay,
stack with and without air, move with and without a leave pattern, volume limit
and disabling it, fast mode, queued edits, the history world guard, undo,
sphere/cylinder selection filtering, and a `.schem` round-trip.
