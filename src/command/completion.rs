//! Command and argument completion, driven by the registry.

use crate::commands::WorldEditService;

use super::args::tokenize;
use super::context::CompletionContext;
use super::registry::{self, Permit};

pub(crate) const SELECTION_SHAPES: &[&str] = &["cuboid", "sphere", "cylinder"];
pub(crate) const FLIP_DIRECTIONS: &[&str] = &["north", "south", "east", "west", "up", "down"];
pub(crate) const AXIS_DIRECTIONS: &[&str] = &["north", "south", "east", "west", "up", "down"];
pub(crate) const SCHEM_SUBCOMMANDS: &[&str] = &[
    "save",
    "load",
    "list",
    "delete",
    "formats",
    "listformats",
    "share",
];
pub(crate) const MODULE_SUBCOMMANDS: &[&str] =
    &["new", "edit", "save", "exit", "paste", "list", "delete"];
pub(crate) const IMPORT_SUBCOMMANDS: &[&str] = &["mount", "unmount", "clip"];

/// Command, module and mount completions for an in-progress input.
pub fn complete(
    service: &WorldEditService,
    player: &str,
    input: &str,
    permit: &dyn Permit,
) -> Vec<String> {
    let trimmed = input.trim_start();
    let trailing = trimmed.chars().last().is_some_and(char::is_whitespace);
    let tokens = tokenize(trimmed).unwrap_or_default();
    let mut out = Vec::new();

    if tokens.is_empty() {
        for command in registry::commands() {
            if permit.allowed(player, command.permission()) {
                out.push(command.name().to_owned());
            }
        }
        return finish(out);
    }

    let first = tokens[0].to_ascii_lowercase();
    if tokens.len() == 1 && !trailing {
        for command in registry::commands() {
            if command.name().starts_with(&first) && permit.allowed(player, command.permission()) {
                out.push(command.name().to_owned());
            }
        }
        return finish(out);
    }

    let command = registry::canonical_command(&first);
    if !registry::can_use(permit, player, &command) {
        return Vec::new();
    }
    let current = if trailing {
        ""
    } else {
        tokens.last().map(String::as_str).unwrap_or("")
    };
    let arg_index = if trailing {
        tokens.len().saturating_sub(1)
    } else {
        tokens.len().saturating_sub(2)
    };

    let ctx = CompletionContext {
        player,
        tokens: &tokens,
        current,
        arg_index,
        permit,
        service,
    };
    let mut found = registry::find(&command)
        .map(|command| command.complete(&ctx))
        .unwrap_or_default();
    out.append(&mut found);
    finish(out)
}

/// Sorted, de-duplicated completions.
pub(crate) fn finish(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values.dedup();
    values
}

/// Push every candidate that starts with `current`.
pub(crate) fn push_prefix(out: &mut Vec<String>, candidates: &[&str], current: &str) {
    for candidate in candidates {
        if candidate.starts_with(current) {
            out.push((*candidate).to_owned());
        }
    }
}

/// Push the six axis directions, and optionally `vert`.
pub(crate) fn push_directions(out: &mut Vec<String>, current: &str, include_vert: bool) {
    push_prefix(out, AXIS_DIRECTIONS, current);
    if include_vert && "vert".starts_with(current) {
        out.push("vert".to_owned());
    }
}
