#!/usr/bin/env python3
"""Check the WorldEdit 7.4 parity ledger and print a coverage dashboard.

The ledger is machine-readable: one ``[[command]]`` row per documented
WorldEdit command topic. This checker validates the schema, the 188-topic
inventory, the per-category counts and the paperwork rules, then computes
command coverage (done = 1, partial = 0.5, todo/platform = 0).

It also cross-checks the implementation registry, so a command that exists in
the code cannot silently miss its ledger row. Before and after the command
registry refactor it accepts an explicit ``--registry`` path; without one it
looks for ``src/command/**`` and falls back to ``src/commands.rs``. If the
registry cannot be parsed it warns and still validates the ledger.

Usage:
    python3 tools/parity_check.py
    python3 tools/parity_check.py --registry src/command

Exit status is non-zero for duplicate, missing or malformed rows, an inventory
that drifts from the docs, a registry command without a row, or a ``done`` row
without a test reference.
"""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_LEDGER = ROOT / "PARITY_LEDGER.toml"
DEFAULT_CATEGORIES = ROOT / "parity" / "categories.toml"
DEFAULT_CRATE = ROOT
DEFAULT_REGISTRY = DEFAULT_CRATE / "src"

REQUIRED_FIELDS = (
    "id",
    "category",
    "worldedit",
    "aliases",
    "status",
    "weight",
    "semantics",
    "tests",
    "notes",
    "flags",
)
STATUSES = ("done", "partial", "todo", "platform")
SCORES = {"done": 1.0, "partial": 0.5, "todo": 0.0, "platform": 0.0}
ID_RE = re.compile(r"^[a-z0-9][a-z0-9.-]*$")


class Checker:
    def __init__(self) -> None:
        self.errors: list[str] = []
        self.warnings: list[str] = []

    def error(self, message: str) -> None:
        self.errors.append(message)

    def warn(self, message: str) -> None:
        self.warnings.append(message)


def rel(path: Path) -> str:
    try:
        return path.resolve().relative_to(ROOT).as_posix()
    except ValueError:
        return str(path)


def load_toml(path: Path, checker: Checker) -> dict:
    try:
        with path.open("rb") as handle:
            return tomllib.load(handle)
    except FileNotFoundError:
        checker.error(f"missing file: {rel(path)}")
    except tomllib.TOMLDecodeError as exc:
        checker.error(f"malformed TOML in {rel(path)}: {exc}")
    return {}


def is_str_list(value: object) -> bool:
    return isinstance(value, list) and all(isinstance(item, str) for item in value)


def load_categories(
    path: Path, checker: Checker
) -> tuple[list[str], dict[str, int], set[str], int, set[str]]:
    data = load_toml(path, checker)
    categories = data.get("category", [])
    if not isinstance(categories, list) or not categories:
        checker.error(f"{rel(path)}: expected at least one [[category]] table")
        return [], {}, set(), 0, set()

    order: list[str] = []
    expected: dict[str, int] = {}
    seen: set[str] = set()
    for index, category in enumerate(categories):
        where = f"{rel(path)}: category #{index + 1}"
        if not isinstance(category, dict):
            checker.error(f"{where}: expected a table")
            continue
        slug = category.get("slug")
        title = category.get("title")
        topics = category.get("docs_topics")
        if not isinstance(slug, str) or not slug:
            checker.error(f"{where}: missing string slug")
            continue
        if slug in seen:
            checker.error(f"{where}: duplicate category slug {slug!r}")
            continue
        seen.add(slug)
        if not isinstance(title, str) or not title:
            checker.error(f"{where}: missing string title")
        if not isinstance(topics, int) or isinstance(topics, bool) or topics <= 0:
            checker.error(f"{where}: docs_topics must be a positive integer")
            continue
        order.append(slug)
        expected[slug] = topics

    vocabulary = data.get("vocabulary", {})
    if not isinstance(vocabulary, dict) or not vocabulary:
        checker.error(f"{rel(path)}: missing [vocabulary] table")
        vocabulary = {}
    for token, description in vocabulary.items():
        if not isinstance(description, str):
            checker.error(f"{rel(path)}: vocabulary entry {token!r} needs a string description")

    registry = data.get("registry", {})
    extras = registry.get("sunrise_extras", []) if isinstance(registry, dict) else []
    if not is_str_list(extras):
        checker.error(f"{rel(path)}: registry.sunrise_extras must be an array of strings")
        extras = []

    stated = data.get("expected_topics")
    if not isinstance(stated, int) or isinstance(stated, bool):
        checker.error(f"{rel(path)}: expected_topics must be an integer")
        stated = 0
    total = sum(expected.values())
    if stated and stated != total:
        checker.error(
            f"{rel(path)}: expected_topics is {stated} but categories sum to {total}"
        )
    return order, expected, set(vocabulary), stated or total, set(extras)


def validate_rows(
    data: dict,
    ledger_path: Path,
    order: list[str],
    expected: dict[str, int],
    vocabulary: set[str],
    expected_total: int,
    checker: Checker,
) -> list[dict]:
    rows = data.get("command")
    if not isinstance(rows, list):
        checker.error(f"{rel(ledger_path)}: missing [[command]] rows")
        return []

    category_index = {slug: index for index, slug in enumerate(order)}
    seen_ids: dict[str, int] = {}
    seen_commands: dict[str, int] = {}
    counts: dict[str, int] = {slug: 0 for slug in order}
    valid: list[dict] = []

    for number, row in enumerate(rows, start=1):
        where = f"{rel(ledger_path)}: command #{number}"
        if not isinstance(row, dict):
            checker.error(f"{where}: expected a table")
            continue

        unknown = sorted(set(row) - set(REQUIRED_FIELDS))
        missing = [field for field in REQUIRED_FIELDS if field not in row]
        if unknown:
            checker.error(f"{where}: unknown field(s): {', '.join(unknown)}")
        if missing:
            checker.error(f"{where}: missing field(s): {', '.join(missing)}")
            continue

        row_id = row["id"]
        command = row["worldedit"]
        category = row["category"]
        status = row["status"]
        weight = row["weight"]
        ok = True

        if not isinstance(row_id, str) or not ID_RE.match(row_id):
            checker.error(f"{where}: id must be a dotted lowercase id, got {row_id!r}")
            ok = False
        elif row_id in seen_ids:
            checker.error(f"{where}: duplicate id {row_id!r} (first at row {seen_ids[row_id]})")
            ok = False
        else:
            seen_ids[row_id] = number

        if not isinstance(category, str) or category not in expected:
            checker.error(f"{where}: unknown category {category!r}")
            ok = False

        if not isinstance(command, str) or not command.startswith("/"):
            checker.error(f"{where}: worldedit must be a '/' prefixed command, got {command!r}")
            ok = False
        elif command in seen_commands:
            checker.error(
                f"{where}: duplicate documented command {command!r} "
                f"(first at row {seen_commands[command]})"
            )
            ok = False
        else:
            seen_commands[command] = number

        if not isinstance(status, str) or status not in STATUSES:
            checker.error(f"{where}: status must be one of {', '.join(STATUSES)}, got {status!r}")
            ok = False

        if not isinstance(weight, int) or isinstance(weight, bool) or weight < 1:
            checker.error(f"{where}: weight must be a positive integer")
            ok = False

        if not is_str_list(row["aliases"]):
            checker.error(f"{where}: aliases must be an array of strings")
            ok = False
        else:
            duplicates = {alias for alias in row["aliases"] if row["aliases"].count(alias) > 1}
            if duplicates:
                checker.warn(f"{where}: duplicate alias(es): {', '.join(sorted(duplicates))}")

        if not is_str_list(row["tests"]):
            checker.error(f"{where}: tests must be an array of strings")
            ok = False
        elif status == "done" and not row["tests"]:
            checker.error(f"{where}: done row {row_id!r} has no test reference")

        if not is_str_list(row["semantics"]) or not row["semantics"]:
            checker.error(f"{where}: semantics must be a non-empty array of strings")
            ok = False
        else:
            unknown_semantics = sorted(set(row["semantics"]) - vocabulary)
            if unknown_semantics:
                checker.error(
                    f"{where}: semantics outside the controlled vocabulary: "
                    + ", ".join(unknown_semantics)
                )
                ok = False

        if not is_str_list(row["flags"]):
            checker.error(f"{where}: flags must be an array of strings")
            ok = False
        if not isinstance(row["notes"], str):
            checker.error(f"{where}: notes must be a string")
            ok = False

        if isinstance(category, str) and category in counts:
            counts[category] += 1

        if ok:
            valid.append(row)

    if len(rows) != expected_total:
        checker.error(
            f"{rel(ledger_path)}: found {len(rows)} rows, expected {expected_total} documented topics"
        )

    for slug, wanted in expected.items():
        if counts.get(slug, 0) != wanted:
            checker.error(
                f"{rel(ledger_path)}: category {slug!r} has {counts.get(slug, 0)} rows, "
                f"expected {wanted}"
            )

    ordered = [
        (category_index.get(row["category"], len(order)), row["id"])
        for row in valid
        if isinstance(row.get("category"), str) and isinstance(row.get("id"), str)
    ]
    if ordered != sorted(ordered):
        checker.error(
            f"{rel(ledger_path)}: rows are not sorted by category order then id"
        )

    for row in valid:
        if row["status"] == "partial" and not row["tests"]:
            checker.warn(f"partial row {row['id']!r} has no test reference")
    return valid


def normalise(name: str) -> str:
    return name.strip().lower().lstrip("/")


def parse_rust_names(text: str) -> set[str]:
    names: set[str] = set()

    # src/commands.rs: const COMMANDS: &[&str] = &[ "//wand", ... ];
    for block in re.findall(
        r"const\s+COMMANDS\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\]\s*;", text, re.DOTALL
    ):
        names.update(re.findall(r'"([^"]+)"', block))

    # src/command/**: fn name(&self) -> &'static str { "//wand" }
    for match in re.findall(
        r"fn\s+name\s*\(\s*&self\s*\)\s*->\s*&'static\s+str\s*\{\s*\"([^\"]+)\"",
        text,
    ):
        names.add(match)

    # src/command/**: COMMAND_NAMES / static COMMANDS slices.
    for block in re.findall(
        r"(?:const|static)\s+COMMAND_NAMES\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\]\s*;",
        text,
        re.DOTALL,
    ):
        names.update(re.findall(r'"([^"]+)"', block))

    # src/command/**: CommandSpec::new("//wand", &["//w"], ...)
    for match in re.findall(r'CommandSpec::new\(\s*"([^"]+)"', text):
        names.add(match)
    for block in re.findall(
        r'CommandSpec::new\(\s*"[^"]+"\s*,\s*&\[(.*?)\]\s*,', text, re.DOTALL
    ):
        names.update(re.findall(r'"([^"]+)"', block))

    # src/command/**: fn aliases(&self) -> &'static [&'static str] { &["//w"] }
    for block in re.findall(
        r"fn\s+aliases\s*\(\s*&self\s*\)\s*->\s*&'static\s+\[&'static\s+str\]\s*\{"
        r"\s*&\[(.*?)\]\s*\}",
        text,
        re.DOTALL,
    ):
        names.update(re.findall(r'"([^"]+)"', block))

    # Common const style used by family modules: const NAME: &str = "//wand";
    # Usage constants (`*_USAGE`) hold help text such as "//chunk [-c] [-s]",
    # not command names, so they are not part of the registry.
    for const_name, value in re.findall(
        r'const\s+([A-Z0-9_]+)\s*:\s*&str\s*=\s*"([^"]+)"', text
    ):
        if const_name == "USAGE" or const_name.endswith("_USAGE"):
            continue
        names.add(value)
    names = {
        name
        for name in names
        if name.strip().startswith("/") and "[" not in name and "<" not in name
    }
    return names


def load_registry(path: Path, explicit: bool, checker: Checker) -> tuple[set[str], str]:
    if path.is_file():
        files = [path]
        source = rel(path)
    elif path.is_dir():
        command_dir = path / "command"
        files: list[Path] = []
        if command_dir.is_dir():
            files.extend(sorted(command_dir.rglob("*.rs")))
        # During a registry refactor the legacy match may still be the only
        # place with complete command names, so read both when present.
        if (path / "commands.rs").is_file():
            files.append(path / "commands.rs")
        if not files:
            files = sorted(path.glob("*.rs"))
        if not files:
            message = f"no Rust sources under {rel(path)}"
            if explicit:
                checker.error(message)
            else:
                checker.warn(f"{message}; skipping registry cross-check")
            return set(), ""
        source = rel(path)
    else:
        message = f"registry path does not exist: {path}"
        if explicit:
            checker.error(message)
        else:
            checker.warn(
                f"{message}; command registry not parsed yet, validating the ledger only"
            )
        return set(), ""

    names: set[str] = set()
    for file in files:
        try:
            names.update(parse_rust_names(file.read_text(encoding="utf-8", errors="replace")))
        except OSError as exc:
            checker.warn(f"could not read {rel(file)}: {exc}")

    names = {name for name in names if normalise(name)}
    if not names:
        checker.warn(
            f"no command names found in {source}; "
            "command registry not parsed yet, validating the ledger only"
        )
        return set(), source
    return names, source


def registry_coverage(
    rows: list[dict], registry: set[str], extras: set[str], checker: Checker
) -> None:
    row_names: set[str] = set()
    for row in rows:
        row_names.add(normalise(row["worldedit"]))
        row_names.update(normalise(alias) for alias in row["aliases"])
    row_names.discard("")

    extras_normalised = {normalise(name) for name in extras}
    for command in sorted(registry):
        key = normalise(command)
        if key in row_names or key in extras_normalised or key == "":
            continue
        checker.error(f"registry command {command!r} has no ledger row")


def dashboard(
    rows: list[dict], order: list[str], expected: dict[str, int], registry_note: str
) -> None:
    print("WorldEdit 7.4 parity ledger")
    print(f"  rows: {len(rows)} / {sum(expected.values())} documented topics")
    if registry_note:
        print(f"  registry: {registry_note}")

    width = max([len("category"), *(len(slug) for slug in order)])
    header = (
        f"{'category':<{width}}  topics  done  part  todo  plat   score  coverage"
    )
    print()
    print(header)
    print("-" * len(header))
    total_score = 0.0
    total_topics = 0
    total_weight = 0
    total_weighted = 0.0
    for slug in order:
        category_rows = [row for row in rows if row["category"] == slug]
        counts = {status: 0 for status in STATUSES}
        for row in category_rows:
            counts[row["status"]] += 1
        score = sum(SCORES[row["status"]] * row["weight"] for row in category_rows)
        weight = sum(row["weight"] for row in category_rows)
        topics = expected[slug]
        coverage = 100.0 * score / topics if topics else 0.0
        total_score += score
        total_topics += topics
        total_weight += weight
        total_weighted += score
        print(
            f"{slug:<{width}}  {topics:>6}  {counts['done']:>4}  {counts['partial']:>4}  "
            f"{counts['todo']:>4}  {counts['platform']:>4}  {score:>6.1f}  {coverage:>7.1f}%"
        )
    overall = 100.0 * total_score / total_topics if total_topics else 0.0
    weighted = 100.0 * total_weighted / total_weight if total_weight else 0.0
    print("-" * len(header))
    counts = {status: sum(1 for row in rows if row["status"] == status) for status in STATUSES}
    print(
        f"{'TOTAL':<{width}}  {total_topics:>6}  {counts['done']:>4}  {counts['partial']:>4}  "
        f"{counts['todo']:>4}  {counts['platform']:>4}  {total_score:>6.1f}  {overall:>7.1f}%"
    )
    print()
    print(f"coverage: {overall:.1f}%  weighted: {weighted:.1f}%  (done=1, partial=0.5)")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--ledger",
        type=Path,
        default=DEFAULT_LEDGER,
        help=f"ledger file (default: {rel(DEFAULT_LEDGER)})",
    )
    parser.add_argument(
        "--categories",
        type=Path,
        default=DEFAULT_CATEGORIES,
        help=f"category inventory (default: {rel(DEFAULT_CATEGORIES)})",
    )
    parser.add_argument(
        "--registry",
        type=Path,
        default=None,
        help=(
            "Rust source file or directory for the command registry "
            "(default: src)"
        ),
    )
    args = parser.parse_args(argv)

    checker = Checker()
    order, expected, vocabulary, expected_total, extras = load_categories(
        args.categories, checker
    )
    ledger = load_toml(args.ledger, checker)

    rows: list[dict] = []
    if order and ledger:
        rows = validate_rows(
            ledger,
            args.ledger,
            order,
            expected,
            vocabulary,
            expected_total,
            checker,
        )

    registry_path = args.registry
    explicit = registry_path is not None
    if registry_path is None:
        registry_path = DEFAULT_REGISTRY
    registry, source = load_registry(registry_path, explicit, checker)

    if registry and rows:
        registry_coverage(rows, registry, extras, checker)
    registry_note = ""
    if registry and source:
        parsed = f"{len(registry)} commands from {source}"
        if extras:
            parsed += f" ({len(extras)} declared Sunrise extras)"
        registry_note = parsed
    elif source:
        registry_note = f"{source} (not parsed; ledger-only validation)"

    if rows and order and expected:
        dashboard(rows, order, expected, registry_note)

    for warning in checker.warnings:
        print(f"warning: {warning}", file=sys.stderr)
    if checker.errors:
        print(file=sys.stderr)
        for error in checker.errors:
            print(f"error: {error}", file=sys.stderr)
        print(f"\nFAIL: {len(checker.errors)} error(s)", file=sys.stderr)
        return 1
    print("\nOK: ledger and registry agree")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
