//! Registry-driven permissions: every command node is known and listed, and
//! `ConfigPermit` enforces config grants with registry validation.

mod common;

use std::collections::BTreeMap;

use sunrise_worldedit::command::registry::{commands, is_known_permission, registered_permissions};
use sunrise_worldedit::config::{ConfigPermit, WorldEditConfig};
use sunrise_worldedit::world::PermissionCheck;
use sunrise_worldedit::{MemoryWorld, PERMISSIONS, WorldEditError, WorldEditService};

fn service(config: &WorldEditConfig) -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = WorldEditConfig {
        modules_dir: dir.path().to_path_buf(),
        ..config.clone()
    };
    (WorldEditService::with_config(config), dir)
}

#[test]
fn every_registered_command_permission_is_known_and_listed_in_permissions() {
    for command in commands() {
        let node = command.permission();
        assert!(
            PERMISSIONS.contains(&node),
            "{} uses {node} which is missing from PERMISSIONS",
            command.name()
        );
        assert!(
            is_known_permission(node),
            "{node} is not a known permission"
        );
    }

    let mut sorted = PERMISSIONS.to_vec();
    sorted.sort_unstable();
    let mut unique = sorted.clone();
    unique.dedup();
    assert_eq!(unique, sorted, "PERMISSIONS contains duplicates");
    assert_eq!(registered_permissions(), unique.as_slice());
}

#[test]
fn config_permit_handles_exact_prefix_wildcard_and_player_wildcard() {
    let config = WorldEditConfig {
        permissions: BTreeMap::from([
            (
                "alice".to_owned(),
                vec![
                    "sunrise.worldedit.global-mask".to_owned(),
                    "sunrise.worldedit.navigation.*".to_owned(),
                ],
            ),
            ("bob".to_owned(), vec!["*".to_owned()]),
            ("*".to_owned(), vec!["sunrise.worldedit.version".to_owned()]),
        ]),
        ..WorldEditConfig::default()
    };

    let permit: ConfigPermit<'_> = config.permit();
    assert!(permit.allowed("alice", "sunrise.worldedit.global-mask"));
    assert!(permit.allowed("alice", "sunrise.worldedit.navigation.up"));
    assert!(permit.allowed("alice", "sunrise.worldedit.navigation.ascend"));
    assert!(!permit.allowed("alice", "sunrise.worldedit.set"));
    assert!(permit.allowed("bob", "sunrise.worldedit.set"));
    assert!(permit.allowed("carol", "sunrise.worldedit.version"));
    assert!(!permit.allowed("carol", "sunrise.worldedit.set"));

    assert!(PermissionCheck::allowed(
        &config,
        "alice",
        "sunrise.worldedit.global-mask"
    ));
    assert!(!PermissionCheck::allowed(
        &config,
        "alice",
        "sunrise.worldedit.set"
    ));

    let (mut service, _dir) = service(&config);
    let mut world = MemoryWorld::new(common::WORLD);
    let mut sink = Vec::new();

    service
        .execute("bob", "//help", &permit, &mut world, &mut sink)
        .expect("global wildcard allows //help");
    assert!(matches!(
        service.execute("alice", "//set stone", &permit, &mut world, &mut sink),
        Err(WorldEditError::PermissionDenied(_))
    ));
    assert!(!matches!(
        service.execute("alice", "//up 1", &permit, &mut world, &mut sink),
        Err(WorldEditError::PermissionDenied(_))
    ));

    let up = service.complete("alice", "//u", &permit);
    assert!(up.contains(&"//up".to_owned()), "{up:?}");
    assert!(up.contains(&"//unstuck".to_owned()), "{up:?}");
    let set = service.complete("alice", "//s", &permit);
    assert!(!set.contains(&"//set".to_owned()), "{set:?}");
}

#[test]
fn config_permit_rejects_unregistered_nodes_even_with_wildcard() {
    let config = WorldEditConfig {
        permissions: BTreeMap::from([("*".to_owned(), vec!["*".to_owned()])]),
        ..WorldEditConfig::default()
    };

    assert!(!config.permission_allowed("alice", "sunrise.worldedit.does_not_exist"));
    assert!(config.permission_allowed("alice", "sunrise.worldedit.set"));
}
