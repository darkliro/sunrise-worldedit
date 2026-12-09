//! The command registry keeps every command, its metadata and its aliases in
//! sync with the tree the service dispatches.

use sunrise_worldedit::command::registry::{COMMAND_NAMES, commands, resolve};
use sunrise_worldedit::*;

/// The command set the tree accepted before the registry refactor, kept here
/// as an independent expected value. New families may add commands; these must
/// remain registered.
const LEGACY: &[&str] = &[
    "//wand",
    "//pos1",
    "//pos2",
    "//sel",
    "//size",
    "//count",
    "//distr",
    "//shift",
    "//expand",
    "//contract",
    "//outset",
    "//inset",
    "//desel",
    "//set",
    "//replace",
    "//walls",
    "//faces",
    "//outline",
    "//hollow",
    "//overlay",
    "//stack",
    "//move",
    "//copy",
    "//cut",
    "//paste",
    "//rotate",
    "//flip",
    "//undo",
    "//redo",
    "//clearhistory",
    "//limit",
    "//fast",
    "//schem",
    "/module",
    "/import",
];

fn service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    (WorldEditService::new(dir.path()), dir)
}

struct DenyNode(&'static str);

impl PermissionCheck for DenyNode {
    fn allowed(&self, _player: &str, node: &str) -> bool {
        node != self.0
    }
}

#[test]
fn every_legacy_command_is_registered_exactly_once() {
    let registered: Vec<&str> = commands().iter().map(|command| command.name()).collect();
    for name in LEGACY {
        let count = registered
            .iter()
            .filter(|registered| *registered == name)
            .count();
        assert_eq!(count, 1, "{name} is registered {count} times");
    }
    let mut unique = registered.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), registered.len(), "duplicate command names");
}

#[test]
fn every_command_has_a_permission_and_a_usage() {
    for command in commands() {
        assert!(
            !command.permission().is_empty(),
            "{} has no permission node",
            command.name()
        );
        assert!(
            !command.usages().is_empty(),
            "{} has no usage",
            command.name()
        );
        for usage in command.usages() {
            assert!(!usage.is_empty(), "{} has an empty usage", command.name());
        }
    }
}

#[test]
fn the_unknown_command_message_keeps_the_legacy_commands() {
    for name in LEGACY {
        assert!(
            COMMAND_NAMES.contains(name),
            "{name} missing from COMMAND_NAMES"
        );
    }
}

#[test]
fn canonical_names_and_aliases_resolve_to_the_same_command() {
    for command in commands() {
        let canonical = resolve(command.name()).expect("canonical name resolves");
        assert_eq!(canonical.name(), command.name());
        for alias in command.aliases() {
            let resolved = resolve(alias).unwrap_or_else(|| panic!("{alias} does not resolve"));
            assert_eq!(resolved.name(), command.name(), "{alias} resolved wrongly");
        }
    }
    for (raw, expected) in [
        ("set", "//set"),
        ("/set", "//set"),
        ("//set", "//set"),
        ("module", "/module"),
        ("/module", "/module"),
        ("import", "/import"),
        ("schem", "//schem"),
    ] {
        assert_eq!(resolve(raw).map(|command| command.name()), Some(expected));
    }
    assert!(resolve("//not-a-command").is_none());
}

#[test]
fn completion_lists_commands_and_arguments_from_the_registry() {
    let (service, _dir) = service();

    let all = service.complete("alice", "", &AllowAll);
    for name in LEGACY {
        assert!(
            all.contains(&(*name).to_owned()),
            "{name} missing from completions"
        );
    }
    let mut registered: Vec<String> = commands()
        .iter()
        .map(|command| command.name().to_owned())
        .collect();
    registered.sort();
    let mut completed = all.clone();
    completed.sort();
    completed.dedup();
    assert_eq!(
        completed, registered,
        "completion does not match the registry"
    );

    let shifted = service.complete("alice", "//s", &AllowAll);
    for name in ["//schem", "//sel", "//set", "//shift", "//size", "//stack"] {
        assert!(
            shifted.contains(&name.to_owned()),
            "{name} missing from {shifted:?}"
        );
    }

    let shapes = service.complete("alice", "//sel ", &AllowAll);
    assert_eq!(shapes, ["cuboid", "cylinder", "sphere"]);

    let shapes = service.complete("alice", "//sel c", &AllowAll);
    assert_eq!(shapes, ["cuboid", "cylinder"]);

    let expand = service.complete("alice", "//expand ", &AllowAll);
    assert_eq!(
        expand,
        ["down", "east", "north", "south", "up", "vert", "west"]
    );

    assert!(service.complete("alice", "//paste ", &AllowAll).is_empty());
}

#[test]
fn completion_filters_on_the_command_permission() {
    let (service, _dir) = service();
    let permit = DenyNode("sunrise.worldedit.set");
    let completions = service.complete("alice", "//s", &permit);
    assert!(!completions.contains(&"//set".to_owned()));
    assert!(completions.contains(&"//size".to_owned()));
}
