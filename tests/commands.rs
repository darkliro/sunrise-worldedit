//! The command tree: selection, editing, clipboard, history, modules and
//! permissions.

mod common;

use glam::IVec3;
use sunrise_worldedit::*;

fn service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    (WorldEditService::new(dir.path()), dir)
}

fn exec(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> Result<CommandResponse> {
    let mut sink: Vec<String> = Vec::new();
    let result = service.execute("alice", command, &AllowAll, world, &mut sink);
    result.map(|mut response| {
        response.messages.extend(sink);
        response
    })
}

fn exec_ok(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    command: &str,
) -> CommandResponse {
    exec(service, world, command).unwrap_or_else(|e| panic!("command {command:?} failed: {e}"))
}

fn has_count(messages: &[String]) -> bool {
    messages
        .iter()
        .any(|m| m.chars().any(|c| c.is_ascii_digit()))
}

/// The canonical stairs state held in the player's clipboard.
fn clipboard_stairs(service: &WorldEditService) -> String {
    let clipboard = service.sessions.clipboard("alice").expect("clipboard");
    clipboard
        .block
        .palette
        .iter()
        .find(|state| state.contains("oak_stairs"))
        .cloned()
        .expect("clipboard holds the copied stairs")
}

fn full_selection(service: &mut WorldEditService, min: IVec3, max: IVec3) {
    service.set_selection("alice", common::selection(min, max));
}

#[test]
fn tokenize_handles_quotes_and_whitespace() {
    let tokens =
        tokenize("//set \"minecraft:oak_stairs[facing=north, half=bottom]\"").expect("tokenize");
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[1], "minecraft:oak_stairs[facing=north, half=bottom]");

    let tokens = tokenize("say 'hello world'").expect("tokenize");
    assert_eq!(tokens, vec!["say".to_owned(), "hello world".to_owned()]);

    assert!(tokenize("say 'unterminated").is_err());
    assert_eq!(tokenize("   ").expect("blank"), Vec::<String>::new());
}

#[test]
fn wand_command_reports_the_wand_item() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let response = exec_ok(&mut service, &mut world, "//wand");
    assert!(
        !response.messages.is_empty(),
        "//wand should explain the wand"
    );
    let text = response.messages.join("\n").to_lowercase();
    assert!(
        text.contains("wooden_axe") || text.contains("wand"),
        "got {text}"
    );
}

#[test]
fn pos_commands_set_a_selection() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    let _ = exec(&mut service, &mut world, "//pos1 0,0,0");
    if service.selection("alice").is_none() {
        exec_ok(&mut service, &mut world, "//pos1 0 0 0");
    }
    let _ = exec(&mut service, &mut world, "//pos2 2,2,2");
    if service.selection("alice").map(CuboidSelection::volume) != Some(27) {
        exec_ok(&mut service, &mut world, "//pos2 2 2 2");
    }

    let selection = service.selection("alice").expect("selection");
    assert_eq!(selection.min(), IVec3::ZERO);
    assert_eq!(selection.max(), IVec3::new(2, 2, 2));
    assert_eq!(selection.volume(), 27);
}

#[test]
fn set_command_fills_the_selection_and_reports_a_count() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    full_selection(&mut service, IVec3::ZERO, IVec3::new(1, 1, 1));
    common::fill_air(
        &mut world,
        &common::selection(IVec3::ZERO, IVec3::new(1, 1, 1)),
    );

    let response = exec_ok(&mut service, &mut world, "//set stone");
    assert!(
        has_count(&response.messages),
        "messages: {:?}",
        response.messages
    );
    for pos in common::selection(IVec3::ZERO, IVec3::new(1, 1, 1)).iter() {
        assert_eq!(
            world.block_state(pos).as_deref().map(common::state_name),
            Some("minecraft:stone"),
            "missing stone at {pos}"
        );
    }
}

#[test]
fn replace_command_changes_only_the_masked_block() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    full_selection(&mut service, IVec3::ZERO, IVec3::new(2, 0, 0));
    for x in 0..3 {
        let state = if x == 1 {
            "minecraft:gold_block"
        } else {
            "minecraft:stone"
        };
        world.put(IVec3::new(x, 0, 0), state);
    }

    let response = exec_ok(&mut service, &mut world, "//replace stone dirt");
    assert!(
        has_count(&response.messages),
        "messages: {:?}",
        response.messages
    );
    assert_eq!(
        world
            .block_state(IVec3::new(0, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:dirt")
    );
    assert_eq!(
        world
            .block_state(IVec3::new(1, 0, 0))
            .as_deref()
            .map(common::state_name),
        Some("minecraft:gold_block"),
        "unmatched block must stay"
    );
}

#[test]
fn copy_paste_rotate_flip_and_desel_commands() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    world.put(
        IVec3::ZERO,
        "minecraft:oak_stairs[facing=north,shape=inner_left,half=bottom]",
    );
    full_selection(&mut service, IVec3::ZERO, IVec3::new(1, 0, 1));

    exec_ok(&mut service, &mut world, "//copy");
    assert!(
        service.sessions.clipboard("alice").is_some(),
        "//copy should leave a clipboard"
    );

    exec_ok(&mut service, &mut world, "//rotate 90");
    let stairs = clipboard_stairs(&service);
    assert!(
        stairs.contains("facing=east"),
        "90-degree rotation: {stairs}"
    );
    assert!(
        stairs.contains("shape=inner_left"),
        "rotation keeps the shape: {stairs}"
    );

    exec_ok(&mut service, &mut world, "//flip");
    let stairs = clipboard_stairs(&service);
    assert!(
        stairs.contains("shape=inner_right"),
        "flip should mirror the inner corner: {stairs}"
    );

    // Paste somewhere else, ignoring air, and check at least one block landed.
    let destination = common::selection(IVec3::new(20, 0, 0), IVec3::new(21, 0, 1));
    common::fill_air(&mut world, &destination);
    full_selection(&mut service, IVec3::new(20, 0, 0), IVec3::new(21, 0, 1));
    let response = exec_ok(&mut service, &mut world, "//paste -a");
    assert!(
        response.blocks_changed > 0 || !response.messages.is_empty(),
        "//paste should report what it did"
    );
    let pasted = (20..22)
        .flat_map(|x| (0..2).map(move |z| IVec3::new(x, 0, z)))
        .any(|pos| world.block_state(pos).is_some());
    assert!(pasted, "paste should write blocks near the new selection");

    exec_ok(&mut service, &mut world, "//desel");
    assert!(
        service.selection("alice").is_none(),
        "//desel clears the selection"
    );
    assert!(service.visuals.selection("alice").is_none());
}

#[test]
fn undo_and_redo_commands_restore_the_world() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let selection = common::selection(IVec3::ZERO, IVec3::new(1, 1, 1));
    common::fill_air(&mut world, &selection);
    service.set_selection("alice", selection.clone());

    exec_ok(&mut service, &mut world, "//set stone");
    assert!(common::is_filled(&world, IVec3::ZERO));

    exec_ok(&mut service, &mut world, "//undo");
    assert!(
        !common::is_filled(&world, IVec3::ZERO),
        "//undo should remove the fresh blocks"
    );

    exec_ok(&mut service, &mut world, "//redo");
    assert_eq!(
        world
            .block_state(IVec3::ZERO)
            .as_deref()
            .map(common::state_name),
        Some("minecraft:stone"),
        "//redo should restore the edit"
    );
}

#[test]
fn denied_permission_blocks_the_edit() {
    struct DenyAll;
    impl PermissionCheck for DenyAll {
        fn allowed(&self, _player: &str, _node: &str) -> bool {
            false
        }
    }

    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    full_selection(&mut service, IVec3::ZERO, IVec3::new(1, 1, 1));

    let mut sink: Vec<String> = Vec::new();
    let result = service.execute("alice", "//set stone", &DenyAll, &mut world, &mut sink);

    match result {
        Err(WorldEditError::PermissionDenied(_)) => {}
        Err(other) => panic!("expected a permission error, got {other:?}"),
        Ok(response) => {
            let text = response
                .messages
                .iter()
                .chain(sink.iter())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            assert!(
                text.contains("permission") || text.contains("denied"),
                "a denied command must say why: {text}"
            );
        }
    }
    assert!(
        !common::is_filled(&world, IVec3::ZERO),
        "an unauthorised command must not edit the world"
    );
}

#[test]
fn module_commands_create_save_list_and_delete() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    exec_ok(&mut service, &mut world, "/module new arena 4,4,4");
    assert!(
        service.studio.is_active("alice"),
        "new starts a studio session"
    );

    exec_ok(&mut service, &mut world, "/module save arena");
    let list = service.modules.list().expect("list");
    assert!(list.contains(&"arena".to_owned()), "list was {list:?}");
    assert!(service.modules.load("arena").is_ok(), "saved module loads");

    let response = exec_ok(&mut service, &mut world, "/module list");
    assert!(
        response.messages.iter().any(|m| m.contains("arena")),
        "list should mention the module: {:?}",
        response.messages
    );

    exec_ok(&mut service, &mut world, "/module delete arena");
    assert!(
        !service
            .modules
            .list()
            .expect("list")
            .contains(&"arena".to_owned()),
        "delete removes the module from the library"
    );
}

#[test]
fn import_mount_of_a_missing_directory_is_reported() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let missing = std::env::temp_dir().join("sunrise-worldedit-no-such-world");

    let result = exec(
        &mut service,
        &mut world,
        &format!("/import mount ghost {}", missing.display()),
    );
    match result {
        Err(WorldEditError::NotFound(_)) | Err(WorldEditError::Io(_)) => {}
        Err(other) => panic!("unexpected mount error: {other:?}"),
        Ok(response) => {
            let text = response.messages.join(" ").to_lowercase();
            assert!(
                text.contains("mount")
                    || text.contains("not found")
                    || text.contains("region")
                    || text.contains("error"),
                "mount failure should be reported: {text}"
            );
        }
    }
    assert!(
        service.mounts.is_empty(),
        "a failed mount must not be stored"
    );
}

#[test]
fn disconnect_clears_selection_and_visuals() {
    let (mut service, _dir) = service();
    full_selection(&mut service, IVec3::ZERO, IVec3::new(1, 1, 1));
    assert!(service.selection("alice").is_some());
    assert!(service.visuals.selection("alice").is_some());

    service.on_disconnect("alice");
    assert!(service.selection("alice").is_none());
    assert!(service.visuals.selection("alice").is_none());
    assert!(service.visuals.is_empty());
}
