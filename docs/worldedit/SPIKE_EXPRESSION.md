# SPIKE 0.8c — Expression and scripting foundation

Status: research spike, 2026-12-09.
Scope: choose and design the expression/scripting foundation for WorldEdit 7.4
parity. This document is design only: no source, manifest, test or lockfile
change is part of this spike.

Consumers: `//calculate` (`//calc`, `//eval`, `//evaluate`, `//solve`),
`//generate` (`//gen`, `//g`), `//generatebiome` (`//genbiome`, `//gb`),
`//deform`, `/brush deform`, and eventually `//cs` / `/.s`.

## 0. Sources and clean-room boundary

Readable sources used here:

- Expression syntax: <https://worldedit.enginehub.org/en/latest/usage/other/expressions/>
- CraftScripts: <https://worldedit.enginehub.org/en/latest/usage/other/craftscripts/>
- Generation: <https://worldedit.enginehub.org/en/latest/usage/generation/>
- Region operations (`//deform`): <https://worldedit.enginehub.org/en/latest/usage/regions/regionops/>
- Command surface: <https://worldedit.enginehub.org/en/latest/commands/>
- CraftScript API examples in the public documentation above.

WorldEdit itself is GPL-3.0. Repository policy says GPL source is
**off limits even to read**, so this design is written from the published
documentation and from observed command behaviour only. The same rule forbids
copying or paraphrasing WorldEdit's expression parser/interpreter. Phase 0.5's
pinned WorldEdit server may be used as a black-box oracle ("run and observe"),
never as a source-reading exercise.

The report intentionally does not use `java.lang.Math` sources either. Math
behaviour comes from `sunrise_core::jmath` (already the repository's
HotSpot-exact `Math`) and from JVM observation where a value is not yet covered.

---

## 1. Required semantics and feature checklist

### 1.1 Where expressions are used

| Command | Expression role | Variables supplied by the command |
|---|---|---|
| `//calculate` (`//calc`, `//eval`, `//evaluate`, `//solve`) | Evaluate once and print the result | none; assignments create temporaries |
| `//generate` (`//gen`, `//g`) | Shape predicate per block; result `> 0` means "part of the shape" | `x,y,z`, plus writable `type,data` |
| `//generatebiome` (`//genbiome`, `//gb`) | Shape predicate per block; result `> 0` selects biome cells | `x,y,z` |
| `//deform` | Per block, mutate `x,y,z` to the source coordinate to copy from | `x,y,z`; writable |
| `/brush deform` | Same as `//deform` over the brush volume | `x,y,z`; writable |
| CraftScript facade | General scripting; expression engine is not the script language | player/session/world objects |

Command flags that change coordinate semantics:

- `//generate` / `//generatebiome`: `-h` hollow, `-r` raw game coordinates,
  `-c` selection centre origin, `-o` placement origin.
- `//deform`: `-l` read from the clipboard instead of the world, `-r`, `-c`,
  `-o`. Default is the normalised coordinate system.
- `/brush deform`: `-r`, `-o`; default origin is the brush target point.
- `//generatebiome` additionally needs a biome-capable world (`biomes`
  capability) and the `worldedit.generation.shape.biome` permission.

### 1.2 Lexical and statement semantics

From the expression syntax page:

- Java-like lexer with `//` line comments (and whatever block-comment form the
  oracle accepts).
- Final semicolons may be omitted in most cases.
- The last value of a statement sequence is the result, even without `return`.
- A block `{ ... }` is a statement sequence and itself yields the last value.
- Statements: expression statements, blocks, `if`/`else` (with dangling-`else`
  binding to the nearest `if`), `while`, `do ... while`, C-style
  `for (init; cond; step)`, and the simple `for (counter = first, last)`.
- Loops are capped at 256 iterations by WorldEdit. This is a semantic limit,
  not just a safety limit: a 257th iteration must raise the same class of
  evaluation error the oracle reports.
- `if` conditions use "greater than zero is true"; booleans are numbers.

### 1.3 Operators

Required operators, with the documented precedence deviations from Java:

| Group | Operators | Notes |
|---|---|---|
| Postfix | `expr!`, `var++`, `var--` | factorial has priority 2 |
| Prefix | `-x`, `+x`, `~x`, `!x`, `++x`, `--x` | |
| Power | `x ^ y` | priority between unary and multiplicative; right-associative assumption, oracle-tested (see §5) |
| Multiplicative | `* / %` | |
| Additive | `+ -` | |
| Shift | `<< >>` | 32-bit integer interpretation |
| Relational | `< > <= >=` | |
| Equality / near | `== != ~=` | `~=` has priority 7 |
| Logical AND | `&&` | short-circuit? Documented as logical; oracle-test side effects |
| Logical OR | `\|\|` | same |
| Ternary | `cond ? a : b` | single expressions only |
| Assignment | `= += -= *= /= %= ^=` | right-associative; assigning an unknown name creates a temporary |

The documented grammar has **no** binary `&`, `|` or `^`-as-xor. `^` is power.
Bitwise operations are only `<<`, `>>` and unary `~`.

### 1.4 Functions and constants

Math functions (all take/return doubles; Java `Math` semantics where relevant):

`abs`, `acos`, `asin`, `atan2`, `atan`, `cbrt`, `ceil`, `cos`, `cosh`, `exp`,
`floor`, `ln`, `log`, `log10`, `max` (2 or 3 args), `min` (2 or 3 args),
`rint`, `round`, `sin`, `sinh`, `sqrt`, `tan`, `tanh`.

Additional documented functions:

- `rotate(x, y, angle)` — rotates a coordinate pair in radians; lvalue
  arguments.
- `swap(x, y)` — swaps the contents of two variables; lvalue arguments.
- `random()` — positive value below 1.0.
- `randint(max)` — positive integer below `max`.
- `perlin(seed, x, y, z, frequency, octaves, persistence)`.
- `voronoi(seed, x, y, z, frequency)`.
- `ridgedmulti(seed, x, y, z, frequency, octaves)`.
- Block queries: `query(x, y, z, type, data)`,
  `queryRel(dx, dy, dz, type, data)`, `queryAbs(xp, yp, zp, type, data)`.
  `type`/`data` are in/out variables and use legacy numeric ids.
- Buffers: `megabuf(index)`, `megabuf(index, value)`, `gmegabuf(...)`,
  `closest(x, y, z, index, count, stride)` and its `g` form.

Constants: `e`, `pi`, `true` (= 1), `false` (= 0), none assignable.

Sunrise extensions (optional, non-conflicting, useful in scripts): `clamp(x,
lo, hi)`, `lerp(a, b, t)`. `if` is a statement and must not also be a function.

### 1.5 Values, vectors and block states

- WorldEdit expressions are **scalar only** ("No objects"). There is no vector
  value in the expression language. `rotate` and `swap` are lvalue helpers over
  scalar variables. Vectors belong to the scripting facade (`vec3`, script
  `BlockVector3` equivalents), not to `expression.rs`.
- `type`/`data` are the only block values visible to an expression and are
  legacy numeric ids. The docs explicitly say they are undefined for 1.13+
  blocks. Sunrise stores canonical state strings, so this needs a compatibility
  resolver (§3.6), not a numeric registry id in the expression core.
- There are no string values in the expression language. String arguments are
  parsed by the command layer (patterns, biome ids, script argv), never by the
  expression evaluator.

### 1.6 Coordinate systems

Implement coordinates as an explicit, testable transform, not as branches
inside the evaluator:

```text
coord = (block - origin) * scale
```

- Default (`//generate`, `//generatebiome`, `//deform`): normalised `-1..1` per
  axis from selection min/max; `scale = 2 / (max - min)`, `origin` at the
  midpoint. A one-block axis evaluates at 0 and must not divide by zero.
- `-r`: raw game coordinates (`origin = 0`, `scale = 1`).
- `-c`: selection centre (`origin = centre`, `scale = 1`).
- `-o`: placement position (`origin = placement`, `scale = 1`).
- `/brush deform`: default origin is the brush target point, `scale = 1`.
- `//deform` with `-l`: the source read is the clipboard, not the world; the
  coordinate transform is unchanged.

The documentation's `//deform y-=1` example conflicts with the documented
normalised default in the same page. The transform is parameterised so the
oracle decides which (`scale` and `origin` per flag). This is a fixture, not an
assumption baked into the evaluator.

### 1.7 Limits and failure semantics

WorldEdit documents a 256-iteration loop cap and a per-player `//timeout`
command for evaluation time. Sunrise needs hard, deterministic limits so a
bad command cannot stall a server tick:

| Limit | Suggested default | Notes |
|---|---:|---|
| Source bytes | 8 KiB (commands), 64 KiB (scripts) | configurable |
| AST nodes | 4 096 | parser refuses larger input |
| Interpreter steps per evaluation | 10 000 | one step ≈ one AST node |
| Loop iterations | 256 | WorldEdit semantic cap |
| Call depth | 32 | includes user expressions only |
| Local buffer entries | 1 048 576 f64 (8 MiB) | per evaluation |
| Global buffer entries | 1 048 576 f64 (8 MiB) | per command |
| Wall clock | 50 ms `//calc`, 2 s shape/deform, configurable | checked every 1 024 evaluations; production only |
| Block changes | existing `//limit` / `max_volume` | scripts and generation go through the same check |

All failures must be typed and reported, never silently skipped:

```text
WorldEditError::Expression { kind: Parse | Eval | Limit | Unsupported, message, span? }
```

`Unsupported` is for a capability the host lacks (for example `type`/`data`
without a legacy-id table, or a biome shape on a block-only world). It maps to
the existing `CapabilityUnavailable` behaviour at the command boundary.

### 1.8 Feature checklist

Legend: **P0** required for `//calc` + `//generate` + `//deform`; **P1** full
documented expression parity; **P2** scripting facade.

| # | Feature | Priority | Design note |
|---|---|---|---|
| 1 | f64 literals, unary `+/-`, arithmetic, power, factorial | P0 | `jmath::pow` |
| 2 | Variables, assignment, compound assignment, temporaries | P0 | compile names to slots |
| 3 | Comparison, logical, ternary, near (`~=`) | P0 | `~=` tolerance oracle-tested |
| 4 | Prefix/postfix `++`/`--` | P0 | lvalue semantics |
| 5 | Bitwise shifts and complement | P1 | 32-bit integer interpretation |
| 6 | Statement sequences, optional final `;`, last value | P0 | block value |
| 7 | `if`/`else`, dangling else | P0 | |
| 8 | `while`, `do/while`, C `for`, simple `for` | P1 | 256-iteration cap |
| 9 | Constants `e`, `pi`, `true`, `false` | P0 | |
| 10 | Math functions, Java semantics | P0 | `jmath` first; fill gaps |
| 11 | `swap`, `rotate` lvalue functions | P1 | `//deform swap(x,y)` |
| 12 | `random`, `randint` | P1 | deterministic `EditRng`, never OS RNG |
| 13 | Perlin / Voronoi / ridged-multi noise | P1 | clean-room; oracle-calibrated |
| 14 | `query`, `queryRel`, `queryAbs` | P1 | legacy ids only |
| 15 | `megabuf`, `gmegabuf`, `closest` | P1 | bounded vectors |
| 16 | `type`, `data` in/out | P1 | legacy resolver or typed `Unsupported` |
| 17 | `//calc` formatting and errors | P0 | integral values print without `.0` |
| 18 | `//generate` default/`-r`/`-c`/`-o`/`-h` | P0 | hollow needs predicate cache |
| 19 | `//deform` default/`-r`/`-c`/`-o`/`-l`, overlay reads | P0 | write-through overlay |
| 20 | `//generatebiome` + biome capability | P1 | same predicate engine |
| 21 | `/brush deform` | P1 | same evaluator, brush region |
| 22 | `//cs`, `/.s`, `craftscripts/`, args, history | P2 | Rhai facade (§4) |
| 23 | Java `importPackage` / Java class access | — | **not possible**; explicit error |
| 24 | JavaScript source compatibility | — | not in the Rhai primary; see §4.6 |
| 25 | Parser fuzz/property tests, no panics | P1 | mandatory before closure |

---

## 2. Candidate comparison and recommendation

### 2.1 Registry facts (crates.io, checked 2026-12-09)

| Crate | Latest | License | Direct deps | Build / runtime | MSRV | Maintenance |
|---|---:|---|---:|---|---:|---|
| `evalexpr` | 14.0.0 | **AGPL-3.0-only** | 6 | pure Rust, expression evaluator | 1.85.1 | active (2026-11-21) |
| `rhai` | 1.27.0 | MIT OR Apache-2.0 | 24 | pure Rust, bytecode/AST scripting | 1.66 | active (2026-10-21) |
| `boa_engine` | 0.22.0 | Unlicense OR MIT | 77 | pure Rust, JavaScript engine | 1.91 | active (2026-08-28) |
| `rquickjs` | 0.15.0 | MIT | 5 (+ `rquickjs-core`/`-sys`) | QuickJS C, `cc`, FFI | 1.87 | active (2026-11-27) |
| `mlua` | 0.12.3 | MIT | 29 (+ `mlua-sys`) | Lua 5.4/Luau C, `cc`, FFI | 1.88 | active (2026-11-22) |

Direct-dependency counts come from crates.io metadata; transitive trees are
larger (Boa in particular). All five are actively maintained and have Rust
MSRVs below the workspace's `rust-version = "1.95"`.

### 2.2 Evaluation matrix

| Criterion | evalexpr | rhai | boa_engine | rquickjs | mlua |
|---|---|---|---|---|---|
| Repository license allowed | **No** (AGPL) | Yes | Yes | Yes | Yes |
| C toolchain / cross-compile risk | none | none | none | **yes** | **yes** |
| `#![forbid(unsafe_code)]` in this crate unaffected | yes | yes | yes | yes | yes |
| Unsafe FFI inside dependency | no | no C | no | **yes** | **yes** |
| Compile weight / binary size | tiny | small | **large** | medium (C) | medium (C) |
| WorldEdit syntax match | low (no statements/loops) | low (different language) | low (JS, not WE) | low (JS, not WE) | low (Lua) |
| f64 arithmetic | yes | yes | yes (Number) | yes | yes |
| Vector values | tuples only | arrays + custom types | objects/arrays | objects/arrays | tables |
| String values | yes | yes | yes | yes | yes |
| Functions / custom host funcs | functions only | **excellent** | **excellent** | **excellent** | excellent |
| Statements, loops, assignments | no | yes | yes | yes | yes |
| Operation/loop limits | limited | **excellent** (`set_max_operations`, `on_progress`) | good (loop/recursion/stack; no wall-clock interrupt) | **excellent** (memory, stack, interrupt) | good (hook/instruction limits) |
| Determinism | controlled | controlled | must override `Math.random`/`Date` | same | same |
| Per-block evaluation speed | good | moderate (interpreter) | low (JS engine) | high | high |
| Suitability for `//generate`/`//deform` | syntax mismatch | syntax mismatch, slow | syntax mismatch, heavy | syntax mismatch, heavy | syntax mismatch, heavy |
| Suitability for scripting | no | **good** | **good (JS syntax)** | good (JS) | good (Lua) |
| Maintenance risk | active | low | medium (large surface) | medium (C/FFI) | medium (C/FFI) |

### 2.3 Firm recommendation

**Expressions (`//calc`, `//generate`, `//deform`, `//generatebiome`, brush
deform): write the interpreter in-tree in `src/model/expression.rs`. Do not add
an expression crate.**

Reasons, in order:

1. **Syntax is the contract.** Every candidate is either not a statement
   language (evalexpr) or implements a different language. Translating the
   WorldEdit grammar into Rhai/JS/Lua would be a second, lossy parser whose
   deviations are exactly the parity bugs this project is trying to avoid.
2. **Determinism and Java math.** The evaluator must call `jmath`, use the
   repository RNG, enforce the 256-iteration cap and hit exact `//timeout`
   semantics. A general-purpose engine supplies its own numeric and timing
   model. Controlling it costs more than writing the small parser.
3. **License.** `evalexpr` is AGPL-3.0, which repository policy excludes even
   from reading. It is not a candidate. This alone removes the only
   expression-shaped crate from the table.
4. **Performance.** The hot path is one scalar expression per block. A
   tree-walking f64 interpreter is on the order of tens to low hundreds of
   nanoseconds per evaluation; 1M blocks stay in the low hundreds of
   milliseconds, below typical world-write cost. A JS/Lua engine adds context,
   allocation and FFI overhead per block.
5. **Weight.** Zero new dependencies for the engine that ships on every
   worldedit build.

**Fallback (expressions): `rhai` 1.27 only if the in-tree work overruns its
budget.** A Rhai fallback would pre-process/normalise WorldEdit syntax and
accept documented deviations. It is not parity-certified and must not be used
to claim `//generate` parity without differential fixtures. In practice the
fallback is a schedule relief valve, not a target architecture.

**Scripting (`//cs`, `/.s`): `rhai` 1.27 as a feature-gated scripting facade.**
Rhai is MIT/Apache, pure Rust, small, has the strongest operation/time limits
of the pure-Rust candidates, and custom types/functions fit a WorldEdit facade.
The script language is Rhai, not JavaScript and not Java; that is an explicit
platform substitution already allowed by `MASTERPLAN.md` §1 ("Java plugin API /
CraftScript Java API → native Rust extension API; scripting facade for common
WorldEdit script calls").

**Fallback (scripting): `boa_engine` 0.22 behind a separate `scripting-js`
feature, only if maintainers decide JavaScript syntax compatibility is a hard
requirement.** Boa is pure Rust and allowed, but its dependency tree, build
time and binary size are much larger, and it still cannot run Java class
access. `rquickjs` and `mlua` are rejected for build/cross-compile risk and
because they add a C toolchain to every supported platform. Boa is preferred
over them if JS is demanded because it keeps the "players run Rust" property.

### 2.4 Cargo dependency implications

This spike adds nothing. The implementation PRs would make these changes:

```toml
# crates/sunrise-worldedit/Cargo.toml — SCRIPTING PR ONLY, not this spike
[dependencies]
rhai = { version = "1.27", optional = true }

[features]
default = ["scripting"]
scripting = ["dep:rhai"]
```

- `default = ["scripting"]` keeps `//cs` working for the gameplay adapter
  (which depends on `sunrise-worldedit` with default features). Hosts that want
  a minimal build can set `default-features = false`; `//cs` then returns
  `CapabilityUnavailable("scripting")`.
- Do **not** store a `rhai::Engine` in `WorldEditService` by default: Rhai's
  `Engine` is neither `Send` nor `Sync` without the `sync` feature, and
  `WorldEditService` must remain movable to the server thread. Build the engine
  per script invocation (cheap relative to a world edit), or enable `sync`
  only if profiling shows construction matters.
- Verify Rhai's minimal feature set (`std`, `sync` only if the service must be
  `Send`/`Sync`) in the implementation PR with `cargo tree` and an offline
  `--locked` plan.
- The implementation PR updates `Cargo.lock`; the spike must not. The
  `--locked --offline` CI checks will then see a locked crate. No git or path
  dependency, no vendor folder, no C toolchain.
- If the Boa fallback is ever selected: `boa_engine = { version = "0.22",
  optional = true }` plus `scripting-js = ["dep:boa_engine"]`. It must remain
  opt-in and must not become a transitive dependency of the default server
  build.

---

## 3. Proposed `src/model/expression.rs`

### 3.1 Module shape

`MASTERPLAN.md` assigns one owner to `src/model/expression.rs`. Keep the public
surface in one file and private submodules in `src/model/expression/` only if
the file becomes hard to navigate. Suggested split:

```text
src/model/expression.rs        # public API, limits, errors, docs
src/model/expression/lexer.rs  # tokens, comments, literals
src/model/expression/parser.rs # precedence-climbing parser -> AST
src/model/expression/eval.rs   # tree-walking evaluator
src/model/expression/funcs.rs  # built-in function dispatch
```

The command family modules never parse expressions themselves. They call the
API below.

### 3.2 Public API

```rust
use std::ops::Range;
use std::time::Instant;

use glam::{IVec3, DVec3};

use crate::error::{Result, WorldEditError};
use crate::types::{BlockPattern, ParsedState};

/// A parsed, reusable WorldEdit expression.
#[derive(Clone, Debug)]
pub struct Expression {
    program: Program,          // private AST + variable layout
    source: String,            // for error messages / diagnostics
}

/// Parser limits. Defaults are the production caps in §1.7.
#[derive(Clone, Debug)]
pub struct ParseLimits {
    pub max_source_bytes: usize,
    pub max_nodes: usize,
    pub max_call_depth: u32,
}

impl Default for ParseLimits { /* 8 KiB, 4 096, 32 */ }

/// Evaluation limits. `deadline` is `None` in unit tests so results stay
/// deterministic; production commands set it.
#[derive(Clone, Debug)]
pub struct EvalLimits {
    pub max_steps: u64,
    pub max_loop_iterations: u32,
    pub max_call_depth: u32,
    pub max_local_buffer: usize,
    pub max_global_buffer: usize,
    pub deadline: Option<Instant>,
}

impl Default for EvalLimits { /* 10 000, 256, 32, 1<<20, 1<<20, None */ }

#[derive(Clone, Debug, PartialEq)]
pub enum ExprErrorKind {
    Parse,
    Eval,
    Limit,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExpressionError {
    pub kind: ExprErrorKind,
    pub message: String,
    pub span: Option<Range<usize>>,
}

impl From<ExpressionError> for WorldEditError { /* Expression { .. } */ }

impl Expression {
    /// Parse once. The variable layout is part of the program: known names
    /// (`x`, `y`, `z`, `type`, `data`) get fixed slots; temporaries are appended.
    pub fn parse(source: &str, limits: &ParseLimits) -> std::result::Result<Self, ExpressionError>;

    /// Evaluate with the supplied variables and environment.
    pub fn eval(&self, vars: &mut Vars, env: &mut EvalEnv<'_>) -> std::result::Result<f64, ExpressionError>;

    /// Reset every variable to its default (0), keeping the slot table.
    /// Called once per block in `//generate` / `//deform`.
    pub fn reset(&self, vars: &mut Vars);

    /// Diagnostics for `//calc` / script errors.
    pub fn source(&self) -> &str;
}

/// Slot-indexed variable store. No HashMap in the per-block loop.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    values: Vec<f64>,
}

impl Vars {
    pub fn with_layout(expr: &Expression) -> Self;
    pub fn get(&self, name: &str) -> f64;       // 0 when absent
    pub fn set(&mut self, name: &str, value: f64);
    pub fn set_xyz(&mut self, x: f64, y: f64, z: f64);
    pub fn xyz(&self) -> DVec3;
}

/// The read side of an expression: world or clipboard.
pub trait ExpressionSource {
    fn block_at(&self, pos: IVec3) -> Option<ParsedState>;
    fn legacy_block_at(&self, pos: IVec3) -> Option<(i32, i32)>;
    fn biome_at(&self, pos: IVec3) -> Option<String>;
}

/// Seeded randomness for `random()`/`randint()`. The command layer implements
/// this over the proposed `EditRng` from the Phase-0 command context; the
/// expression module never touches an OS RNG.
pub trait ExpressionRng {
    fn next_f64(&mut self) -> f64;
    fn next_below(&mut self, bound: u32) -> u32;
}

/// Per-command evaluation state.
pub struct EvalEnv<'a> {
    pub source: Option<&'a dyn ExpressionSource>,
    pub rng: &'a mut dyn ExpressionRng,
    pub global_buffer: &'a mut Vec<f64>,
    pub local_buffer: Vec<f64>,
    pub limits: EvalLimits,
    pub steps: u64,
}
```

`Vars` must not be a public string map: the parser resolves names to `u16`
slots, which keeps the per-block cost to a vector index and makes `swap(x, y)`
and the `query` in/out parameters natural.

### 3.3 AST and parser

```rust
enum Stmt {
    Expr(Expr),
    Block(Vec<Stmt>),
    If { cond: Expr, then: Box<Stmt>, otherwise: Option<Box<Stmt>> },
    While { cond: Expr, body: Box<Stmt>, do_while: bool },
    For { init: Expr, cond: Expr, step: Expr, body: Box<Stmt> },
    ForRange { var: Slot, first: Expr, last: Expr, body: Box<Stmt> },
}

enum Expr {
    Number(f64),
    Var(Slot),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    Assign(AssignOp, Slot, Box<Expr>),
    IncDec { slot: Slot, delta: f64, postfix: bool },
    Factorial(Box<Expr>),
    Call(FuncId, Vec<Expr>),
}
```

Parser requirements:

- Precedence-climbing (Pratt) parser with a maximum depth and node count.
  Recursion depth is bounded before it can overflow the Rust stack.
- Lexer reports byte spans; every parse error carries a span so `//calc` and
  scripts can point at the offending token.
- Comments: `//` at minimum. If the oracle accepts `/* ... */`, support it;
  pin with a fixture.
- Number literals: decimal and exponent forms. Reject `NaN`/`Infinity`
  identifiers; they can still arise from arithmetic (`0/0`, `1/0`) and must
  follow IEEE-754 double semantics.
- Unknown identifiers are variables only when assigned; reading an unknown
  name yields 0 (WorldEdit's temporary-variable model; oracle-pinned). Unknown
  identifiers followed by `(` are function calls, resolved at parse time
  against the built-in table; unknown functions are parse errors with the name
  in the message.
- `swap`/`rotate`/`query*` arguments are validated as lvalues at parse time
  where the shape is statically known; otherwise the evaluator reports
  `Eval("expected a variable")`.

### 3.4 Evaluator

- Values are `f64` throughout. `true`/`false` are `1.0`/`0.0`.
- Every `eval` starts a fresh step counter and local buffer. The global buffer
  is supplied by the command and may outlive the per-block call.
- `max_steps` decrements on each AST node and each loop iteration. When it
  reaches zero, return `Limit` with the source span. The deadline (if set) is
  checked every 1 024 steps to keep the check cheap.
- Loop cap: a per-loop counter enforces 256 iterations. The `simple for` form
  increments an internal counter and compares against `last`, matching the
  documented "counter exceeds last" rule.
- Short-circuit `&&`/`||`: the documentation does not say whether the right
  operand with side effects runs. The evaluator should implement **Java-style
  short-circuit** (which is what users expect and what the docs call
  "logical"), with a fixture pinning the oracle's behaviour. If the oracle
  differs, change the evaluator, not the test.
- `^` power calls `jmath::pow`. Factorial is defined for non-negative integers
  up to a cap (e.g. 170!, beyond which f64 is infinite); negative/non-integer
  factorial is an `Eval` error. Oracle-test the exact domain.
- `round` uses `jmath::round` (Java `Math.round` → i64) then converts to f64;
  `rint` uses ties-to-even. `abs`, `floor`, `ceil`, `sqrt` use Rust's exact
  IEEE operations. `max`/`min` implement Java's NaN-propagation and signed-zero
  rules, not `f64::max`/`min`'s differing NaN behavior.
- `random()`/`randint()` draw from `EvalEnv::rng`. The command seeds it once
  from the session/operation seed, so a given command has a stable shape.
  `randint(max)` with `max <= 0` is defined by the oracle; default to 0 and
  pin the fixture.
- Noise functions: clean-room implementations calibrated against the oracle.
  `sunrise_core::noise::PerlinNoise` is available for the base lattice; the
  exact WorldEdit octave/frequency mapping is an oracle fixture, not a guess.
  If exact parity proves impossible without reading GPL source, record a
  declared platform note ("noise shape is distribution-equivalent, not
  bit-identical") in the ledger rather than claiming exactness.
- `megabuf(index)` out of range returns 0; setting grows the buffer only up to
  `max_*_buffer`; `closest` iterates at most `count` steps and respects
  `max_steps`.
- `query*` reads through `ExpressionSource`. A host that cannot supply legacy
  `(type, data)` returns `Unsupported("legacy block ids")`. Modern canonical
  states are not silently coerced to numbers.

### 3.5 `//calc` integration

```rust
let expr = Expression::parse(input, &ParseLimits::default())?;
let mut vars = Vars::with_layout(&expr);
let mut env = EvalEnv { source: None, rng, global_buffer: &mut vec![], local_buffer: vec![], limits, steps: 0 };
let value = expr.eval(&mut vars, &mut env)?;
out.send(format_calc_value(value));   // integral -> "3", else shortest round-trip
```

`//calc` uses `worldedit.calc` and has no selection requirement. Errors show
the span and a short message; `NaN`/`Infinity` print in the oracle's spelling.

### 3.6 `type`/`data` compatibility resolver

The expression engine never sees canonical strings. The command layer supplies
a `LegacyBlockResolver` with two operations:

```rust
fn to_legacy(&self, state: &ParsedState) -> Option<(i32, i32)>;
fn from_legacy(&self, id: i32, data: i32) -> Option<ParsedState>;
```

- If the host has a legacy table (the datafix/legacy tables already in
  `sunrise-world` can be inverted where available), implement both. `//generate`
  seeds `type`/`data` from the pattern's legacy id when the pattern has one;
  otherwise they start at 0. This is a separate `P1` work item owned by the
  schematic/datafix area, not by the expression owner.
- If not, `type`/`data` start at 0, are writable, and any attempt to resolve a
  changed pair returns `Unsupported("legacy block ids")` with a clear command
  error. The `<pattern>` argument still works for every modern block, which is
  the common case.
- `//generate`'s `type`/`data` are in/out: after each block evaluation, if the
  variables changed, the resolver supplies the state; otherwise the ordinary
  `BlockPattern` pick is used. This matches the documented
  `//g white_wool data=...; shape` examples.

### 3.7 `//generate` integration

```text
1. Parse the expression once.
2. Compile the coordinate transform from the flags (§1.6).
3. Pass 1: for each block position in the region, reset vars, set
   x/y/z from the transform, evaluate; store `shape[i] = value > 0`.
   Also record the final `type`/`data` when used.
4. If `-h`: pass 2 over the same grid; a cell is placed only if it is in the
   shape and at least one 6-face neighbour is not in the shape (the
   neighbourhood size is oracle-pinned if WorldEdit uses 26-neighbour
   connectivity).
5. Pass 3: for each selected cell, pick from the `BlockPattern` with the
   command RNG (or use the resolved legacy state) and write through the
   existing `EditEngine` so `//limit`, protection and history apply.
```

The predicate cache is one bit per block in the selection. It is bounded by
`max_volume`; for very large selections the command fails with the existing
`LimitExceeded` before allocating the cache. `-h` must not re-evaluate the
expression per neighbour, because side effects (`random`, assignments) would
diverge.

### 3.8 `//deform` integration

```text
1. Parse the expression once.
2. Choose the source: world (default) or clipboard (`-l`).
3. Build a write-through overlay for the selection bounds. Reads check the
   overlay first, then the source. This makes a deform that reads a cell it
   already wrote deterministic and mirrors the expected edit-session view;
   order-dependent cases are pinned by an oracle fixture.
4. For each block in the region:
     reset vars; set x/y/z from the transform of the *current* position;
     evaluate; convert the resulting x/y/z to a source block position;
     read that source through the overlay/source; if the state exists,
     record a pending change for the current position.
5. Commit pending changes through the edit engine as one history entry.
```

Out-of-world or unloaded source cells produce no change for that block (and
increment a counter reported to the player), matching WorldEdit's "nothing to
copy" behaviour. The overlay is bounded by the region volume; the command
checks `//limit` first. `swap(x, y)` therefore works because the evaluator
mutates slots.

### 3.9 `//generatebiome` and `/brush deform`

- `//generatebiome` reuses steps 1–4 with a biome setter instead of a block
  pattern. It checks `PlatformCapabilities::biomes` and returns
  `CapabilityUnavailable("biomes")` otherwise. `-h` uses the same predicate
  cache. Biome writes go through the same world boundary as `//setbiome`, so
  the platform's 3D biome grid (Mojang's 4×4×4 cells and edge fuzzing) applies;
  the expression selects cells, it does not promise finer granularity than the
  world stores.
- `/brush deform` reuses the evaluator over the brush region; its default
  transform is the brush target (`origin = target`, `scale = 1`), and `-r`/`-o`
  override the origin only. The brush's existing `Pattern`/`Mask` and
  `//limit` checks stay in the brush path.

### 3.10 Performance and ownership

- One owner for `src/model/expression.rs` (the `Expr` role in the masterplan).
  Command integration is a separate small PR per command family so the file
  does not become a conflict hotspot.
- Release acceptance: 1M evaluations of a representative predicate
  (`x*x+y*y+z*z < 1`) in under 250 ms on the CI runner, measured in a
  `#[ignore]` benchmark; if missed, compile the AST to a small stack bytecode
  before adding any dependency.

---

## 4. Scripting recommendation

### 4.1 Decision

Use **Rhai 1.27** behind a default-on `scripting` feature. Do **not** attempt to
execute Java or arbitrary JavaScript CraftScripts. The documented `//cs` and
`/.s` commands work; the script language is Sunrise's documented Rhai facade.

This is consistent with `MASTERPLAN.md` §1's declared substitution of the Java
CraftScript API with a native scripting facade.

### 4.2 Command and file contract

- `//cs <filename> [args...]` loads `craftscripts/<filename>` (append `.rhai`
  when no extension is given) from the configured script root.
- `/.s [args...]` reruns the player's last script (stored in the session).
- Path rules: canonicalise under the script root, reject `..`, absolute paths,
  symlinks escaping the root, and files above the size cap. Read-only.
- Script arguments are `argv`; `context.checkArgs(min, max, usage)` reports the
  usage text.
- Permission: `worldedit.scripting` (plus existing edit permissions checked per
  write). Script source is never loaded for a player without it.
- Each run produces one history entry, even when it changed nothing; errors do
  not leave a partial world edit (§4.4).

### 4.3 Facade API

| Global | Contents |
|---|---|
| `context` | `remember() -> EditSession`, `checkArgs(min, max, usage)`, `getBlock(text)`, `getPattern(text)`, `getMask(text)` |
| `player` | `name`, `position` (`vec3`), `getBlockOn()`, `getBlockInFront()`, `getWorld()` |
| `argv` | array of strings |
| `print(...)` | sends to the command's `MessageSink` |
| `WorldEdit` | `block(text)`, `pattern(text)`, `mask(text)`, `vec3(x,y,z)` |
| `random()`, `randint(max)` | deterministic command RNG |

`EditSession` methods (the common CraftScript surface):

```text
sess.setBlock(pos, block)          sess.setBlock(x, y, z, block)
sess.getBlock(pos)                 sess.getBlock(x, y, z)
sess.setBiome(pos, biome)          sess.getBiome(pos)
sess.getMinPoint() / getMaxPoint()
sess.undo()                        # records/commits through the same history
```

Blocks are canonical state values or pattern strings parsed by the existing
`parse_block_state`/`parse_pattern`; a mistake is a script error with a line
number, not a silent air block.

### 4.4 Sandbox and operation limits

- **No ambient authority.** Rhai starts with no file, network, environment,
  process, clock or reflection access. Only the facade functions above are
  registered. `Engine::new()` plus explicit `register_fn` calls; never
  `eval` of host-provided modules.
- **Buffered session.** The script edits a `ScriptSession` holding a read
  snapshot and a pending-change overlay (bounded by `//limit`). On success the
  overlay commits through `EditEngine` as one history entry; on error or
  timeout it is discarded, so a failed script cannot leave a half-built
  structure. Reads consult the overlay first.
- **Snapshot bounds.** The snapshot covers the current selection, the player's
  position and a configurable margin (default 16 blocks). `getBlock` outside it
  returns air and records a warning; the docs state the limitation. This
  avoids handing a script an unbounded live world borrow and keeps the
  `forbid(unsafe_code)` boundary clean.
- **Operation limits.** `Engine::set_max_operations(1_000_000)`,
  `set_max_call_levels(64)`, `set_max_expr_depths(64, 32)`,
  `set_max_string_size`, `set_max_array_size`, `set_max_map_size`.
  `Engine::on_progress` checks a wall-clock deadline (default 250 ms,
  configurable) and returns `Some(token)` to abort. Unlike Boa, Rhai can stop
  a pure-CPU loop at a deadline.
- **Edit limits.** Every `setBlock`/`setBiome` counts against the player's
  `//limit`/`max_volume`, the protection check and the chunk-ready state. A
  script cannot bypass them because it writes through the same session.
- **Determinism.** `random()`/`randint()` use the operation seed; Rhai's
  built-ins do not include a random source. No `Date`-like nondeterminism is
  exposed.
- **Failure reporting.** Parse, runtime and limit errors carry script line and
  column plus a one-line reason. Host-internal type names are not leaked.

### 4.5 What Java-source compatibility can and cannot meet

**Can meet (with the facade):**

- `context.remember()` and the common `EditSession` block get/set calls.
- `player`, `argv`, `context.checkArgs`, `context.getBlock`.
- Pattern/mask/block parsing through Sunrise's existing parsers.
- History/undo integration and the `//limit`/protection model.
- Scripts written in the facade's language (Rhai) run deterministically and
  are sandboxed.

**Cannot meet:**

- Running `.js` CraftScripts as JavaScript with Rhai. Any script using `var`,
  `function`, object literals, `importPackage`, `Packages.*`, Java arrays, or
  Bukkit/NeoForge APIs fails to parse or fails explicitly.
- Java class access, reflection, `WorldEdit.getInstance()`, platform APIs, or
  any `importPackage(Packages.java.*)`.
- Byte-for-byte compatibility with the WorldEdit Java API. The masterplan
  already declares binary/source compatibility a non-goal.

**If JavaScript syntax becomes mandatory:** switch to the Boa fallback, keep
the same facade objects and limits, and add `importPackage`/`Packages` stubs
that throw a clear "Java packages are unavailable" error. Boa cannot solve the
Java-class problem either; it only closes the syntax gap. Do not promise
CraftScript source compatibility in either case.

### 4.6 `.js` handling and migration

- The script root is `craftscripts/`. The command accepts `.rhai` and a bare
  name; if the resolved file ends in `.js`, return a typed error:
  "JavaScript CraftScripts are not supported; port the script to the Rhai
  facade (docs/worldedit/SCRIPTS.md)". This is honest and testable.
- Document the facade in a short `SCRIPTS.md` with the common examples
  (`set white_wool`, `checkArgs`, `getBlock`, `setBiome`) rewritten in Rhai.
- Ledger notes record `not Java-source-compatible` and the platform
  substitution; the command row can still be `done` because its documented
  surface (run a script with arguments, last-script rerun, history) works.

### 4.7 Why not Boa as primary now

Boa is the better choice only if "existing `.js` files must parse" is a hard
product requirement. It costs a large dependency tree and build-time budget on
every build, and it still needs the same facade and the same Java-access
refusal. Rhai delivers the scripting command, limits, determinism and history
at a fraction of the weight. Choose Boa in a later, explicit decision if the
requirement changes; keep the facade trait boundaries so the engine can be
swapped without rewriting the command.

---

## 5. Go/no-go, effort and test plan

### 5.1 Decision

| Item | Decision | Rationale |
|---|---|---|
| Expression engine | **GO — in-tree interpreter** | exact grammar/limits/determinism, zero deps |
| `evalexpr` | **NO** | AGPL-3.0, repository policy excludes it |
| Rhai for expressions | **Fallback only** | wrong syntax; acceptable schedule relief, not parity |
| `//calc`/`//generate`/`//deform` | **GO after 1.1** | P0 commands depend on it |
| `//generatebiome` | **GO, gated on biome capability** | same engine |
| `//cs`/`/.s` with Rhai | **GO, feature-gated, default on** | masterplan's declared facade substitution |
| Boa/rquickjs/mlua | **NO for now** | weight/C/FFI, no Java compatibility gain |
| WorldEdit source reading | **NO** | GPL-3.0, off limits even to read |

No dependency is added by this spike; the expression engine has no Cargo
change at all. The scripting PR is the only one that touches `Cargo.toml` and
`Cargo.lock`.

### 5.2 Effort

Split the masterplan's XL `1.1` into three merge-sized PRs under one owner:

| PR | Scope | Size |
|---|---|---:|
| 1.1a | lexer, parser, AST, spans, parse limits, unit tests | M (2–3 days) |
| 1.1b | evaluator, math/functions, lvalues, loops, buffers, limits, RNG | M–L (3–4 days) |
| 1.1c | `//calc`, `//generate`/`//generatebiome` integration, coordinate transforms, hollow pass | M (2–3 days) |
| 1.1d | `//deform` + `/brush deform`, overlay reads, clipboard source, legacy `type`/`data` bridge | M (2–3 days) |
| 2.17 | Rhai facade, `//cs`/`/.s`, `SCRIPTS.md`, sandbox/limits | M (2–3 days) |

Total: about 10–14 agent-days for expressions plus 2–3 for scripting, in line
with the masterplan's XL/`2.17` estimates. Main schedule risk is noise-function
parity, not the parser.

### 5.3 Test plan

#### Unit tests (in `src/model/expression.rs`)

- Precedence and associativity: `2+3*4`, `-2^2`, `2^-2`, `2^3^2`, `1+2!`,
  `1<<2+1`, `a=b=3`, ternary nesting, `~=` vs `==`.
- Statements: final value, optional semicolons, block value, dangling `else`,
  `if` chain, all four loop forms, 256-iteration boundary (255/256/257).
- Variables: temporaries, compound assignment, prefix/postfix `++`/`--`,
  `swap(x,y)`, `rotate(x,y,angle)`.
- Math: every function at 0, ±1, NaN, ±Infinity, signed zero, large values;
  `max`/`min` NaN/signed-zero cases; `round`/`rint` tie cases; `pow` cases
  against `jmath`.
- Parser errors: unterminated comment/string-free input, unbalanced parens,
  bad assignment target, unknown function, oversized source/node count, empty
  input.
- Limits: infinite `while`, huge loop, deep recursion, oversized buffers,
  expired deadline; all return `Limit`, never panic or hang.
- Determinism: same seed, same `random()` sequence; no `std::random` usage.

#### Fixture tests (`parity/fixtures/expression/*.toml`)

The fixture format should be shared with WP 0.4 and assert final state, not
just "returned Ok".

| Fixture | Assertion |
|---|---|
| `calc_arithmetic` | `//calc` output for a table of expressions |
| `calc_functions` | one value per documented function |
| `calc_errors` | parse/eval/limit error kind and span |
| `generate_torus` | exact set of blocks for the documented torus formula |
| `generate_hollow` | hollow set equals shell of the solid set |
| `generate_flags` | `-r`, `-c`, `-o` and default produce the expected coordinates |
| `generate_unit_axis` | 1×1×1 and 1×N selections do not divide by zero |
| `generate_pattern` | weighted pattern picks with a fixed seed |
| `generate_legacy` | `type`/`data` example when a legacy table is present; typed error otherwise |
| `deform_swap` | `swap(x,y)` flips the selection |
| `deform_translate` | `y-=1` (or the oracle's actual normalised result) |
| `deform_clipboard` | `-l` reads the clipboard, not the world |
| `deform_overlay` | a cell reading an already-written cell matches the oracle |
| `deform_out_of_bounds` | source outside the selection/world leaves the target unchanged |
| `brush_deform` | brush region shape + expression |
| `genbiome` | biome cells set and block-only host returns `CapabilityUnavailable` |
| `script_basic` | Rhai script sets blocks, history has one entry, undo restores |
| `script_limit` | infinite loop aborts at the operation/deadline limit |
| `script_failure_atomic` | a throwing script leaves the world unchanged |
| `script_path` | `..`, absolute path, symlink escape and oversized file rejected |

#### Differential / oracle tests

Use WP 0.5's pinned WorldEdit 7.4 Paper server as a black box (never read its
source):

- Run `//calc` for a corpus of expressions and compare printed values/errors.
- Run `//generate` and `//generatebiome` on a flat test world for the
  documented examples and compare block/biome sets.
- Run `//deform` for translation, rotation, `swap`, normalised/raw/centre/
  placement origins and clipboard source; compare final state.
- Run `/brush deform` at a fixed target; compare the affected set.
- Pin the ambiguous semantics: `^` associativity, `&&`/`||` short-circuit with
  assignments, `~=` tolerance, `//deform` default scale, block-point rounding,
  `randint(0)`, factorial domain, and `type`/`data` on modern blocks.
- The oracle is nightly-only; the committed Rust fixtures must pass without it.

#### Property / fuzz tests

- Parser never panics or exceeds its node/depth budget for arbitrary UTF-8
  input (deterministic corpus first; `cargo-fuzz` optional, no runtime dep).
- Evaluator always terminates within its step/deadline budget.
- Generated ASTs evaluate without index panics; every variable slot is in
  range.
- Differential property: `//generate <expr>` and the equivalent hand-written
  predicate agree on a small grid.

#### Performance

- `#[ignore]` benchmark: 1M evaluations of `x*x+y*y+z*z < 1` in release.
  Acceptance: under 250 ms; if missed, add a bytecode pass in the same module.
- `//generate` on a 128³ selection stays within the edit budget and allocates
  one predicate cache, not one per block.

### 5.4 Acceptance criteria

- Every P0/P1 row in §1.8 has a unit or fixture test.
- `//calc`, `//generate`, `//generatebiome`, `//deform` and `/brush deform`
  have exact final-state fixtures; the ambiguous semantics are pinned by the
  oracle or declared as platform notes.
- No expression evaluation can run unbounded: loop, step, depth, buffer and
  deadline limits are covered by tests.
- No new dependency is needed for expressions; the scripting PR adds Rhai only
  and updates `Cargo.lock` in that PR.
- `cargo test -p sunrise-worldedit`, `clippy -D warnings` and `fmt` are green;
  `cargo check -p sunrise-gameplay` when the adapter integration lands.
- `//cs`/`/.s` are documented as Rhai scripts with a stated
  "not Java-source-compatible" ledger note; a `.js` file produces a clear
  typed error rather than undefined behaviour.

### 5.5 Risks and mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| In-tree parser takes longer than planned | `//generate`/`//deform` blocked | Split 1.1a/b; Rhai fallback only with a recorded parity caveat |
| Exact noise parity unknown | `perlin`/`voronoi` shapes differ | Oracle fixtures; declared platform note if unavoidable |
| `type`/`data` legacy table missing | Some old expressions fail | Typed `Unsupported`, modern `<pattern>` path unaffected; add resolver as separate P1 |
| Rhai script language rejected by users expecting JS | `//cs` perceived as not working | Clear docs, typed `.js` error, Boa fallback decision retained |
| Script timeout leaves edits | Partial structures | Buffered script session commits only on success (§4.4) |
| Timeout nondeterminism in tests | Flaky CI | Unit tests use step limits; wall-clock limits only in dedicated `#[ignore]` tests |
| Future `//cs` needs more world access | Snapshot margin too small | Configurable margin; extend snapshot bounds with a capability, not unsafe borrows |
