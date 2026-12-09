mod common;

use std::sync::Arc;

use glam::IVec3;
use sunrise_core::nbt::Tag;
use sunrise_worldedit::command::scripting::{
    clear_last_script, list_scripts, register_script, unregister_script,
};
use sunrise_worldedit::world::PlatformCapabilities;
use sunrise_worldedit::*;

struct NoScriptingWorld {
    inner: MemoryWorld,
}

impl NoScriptingWorld {
    fn new() -> Self {
        Self {
            inner: MemoryWorld::new(common::WORLD),
        }
    }
}

impl MaskContext for NoScriptingWorld {}

impl WorldEditWorld for NoScriptingWorld {
    fn world_id(&self) -> &str {
        self.inner.world_id()
    }

    fn block_state(&self, pos: IVec3) -> Option<String> {
        WorldEditWorld::block_state(&self.inner, pos)
    }

    fn block_nbt(&self, pos: IVec3) -> Option<Tag> {
        WorldEditWorld::block_nbt(&self.inner, pos)
    }

    fn set_block(&mut self, pos: IVec3, state: &str, nbt: Option<&Tag>) -> Result<()> {
        self.inner.set_block(pos, state, nbt)
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            scripting: false,
            ..self.inner.capabilities()
        }
    }
}

struct DenyAll;

impl PermissionCheck for DenyAll {
    fn allowed(&self, _player: &str, _node: &str) -> bool {
        false
    }
}

fn new_service(scripting: bool) -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut service = WorldEditService::new(dir.path());
    service.config.scripting = scripting;
    (service, dir)
}

fn exec(
    service: &mut WorldEditService,
    player: &str,
    command: &str,
    permit: &dyn Permit,
    world: &mut dyn WorldEditWorld,
) -> Result<CommandResponse> {
    let mut sink: Vec<String> = Vec::new();
    service.execute(player, command, permit, world, &mut sink)
}

fn select_cuboid(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    player: &str,
    a: IVec3,
    b: IVec3,
) {
    let p1 = format!("//pos1 {} {} {}", a.x, a.y, a.z);
    let p2 = format!("//pos2 {} {} {}", b.x, b.y, b.z);
    exec(service, player, &p1, &AllowAll, world).expect("pos1");
    exec(service, player, &p2, &AllowAll, world).expect("pos2");
}

#[test]
fn cs_and_dot_s_require_scripting_capability() {
    let (mut service, _dir) = new_service(false);
    let mut world = MemoryWorld::new(common::WORLD);

    let err = exec(
        &mut service,
        "cap_player",
        "/cs echo hi",
        &AllowAll,
        &mut world,
    )
    .unwrap_err();
    assert_eq!(
        err,
        WorldEditError::CapabilityUnavailable("scripting".to_owned())
    );

    let err = exec(&mut service, "cap_player", "/.s", &AllowAll, &mut world).unwrap_err();
    assert_eq!(
        err,
        WorldEditError::CapabilityUnavailable("scripting".to_owned())
    );

    let (mut enabled, _dir2) = new_service(true);
    let mut no_script_world = NoScriptingWorld::new();
    let err = exec(
        &mut enabled,
        "cap_player",
        "/cs echo hi",
        &AllowAll,
        &mut no_script_world,
    )
    .unwrap_err();
    assert_eq!(
        err,
        WorldEditError::CapabilityUnavailable("scripting".to_owned())
    );
}

#[test]
fn cs_and_dot_s_enforce_permission() {
    let (mut service, _dir) = new_service(true);
    let mut world = MemoryWorld::new(common::WORLD);

    let err = exec(
        &mut service,
        "perm_player",
        "/cs echo hi",
        &DenyAll,
        &mut world,
    )
    .unwrap_err();
    assert_eq!(
        err,
        WorldEditError::PermissionDenied("sunrise.worldedit.scripting.execute".to_owned())
    );

    let err = exec(&mut service, "perm_player", "/.s", &DenyAll, &mut world).unwrap_err();
    assert_eq!(
        err,
        WorldEditError::PermissionDenied("sunrise.worldedit.scripting.execute".to_owned())
    );
}

#[test]
fn cs_builtin_echo_and_js_suffix() {
    let player = "echo_player";
    clear_last_script(player);
    let (mut service, _dir) = new_service(true);
    let mut world = MemoryWorld::new(common::WORLD);

    let resp = exec(
        &mut service,
        player,
        "/cs echo hello world",
        &AllowAll,
        &mut world,
    )
    .expect("echo");
    assert_eq!(resp.messages, vec!["hello world"]);

    let resp = exec(
        &mut service,
        player,
        "/cs echo.js sunrise",
        &AllowAll,
        &mut world,
    )
    .expect("echo.js");
    assert_eq!(resp.messages, vec!["sunrise"]);
}

#[test]
fn cs_builtin_set_and_fill_edit_world_and_record_history() {
    let player = "edit_player";
    clear_last_script(player);
    let (mut service, _dir) = new_service(true);
    let mut world = MemoryWorld::new(common::WORLD);
    common::fill_air(
        &mut world,
        &common::selection(IVec3::new(0, 0, 0), IVec3::new(1, 0, 1)),
    );
    select_cuboid(
        &mut service,
        &mut world,
        player,
        IVec3::new(0, 0, 0),
        IVec3::new(1, 0, 1),
    );
    world.put(IVec3::new(0, 0, 0), "minecraft:dirt");

    let fill_resp = exec(
        &mut service,
        player,
        "/cs fill minecraft:oak_planks",
        &AllowAll,
        &mut world,
    )
    .expect("cs fill");
    assert_eq!(fill_resp.blocks_changed, 3);
    assert_eq!(
        WorldEditWorld::block_state(&world, IVec3::new(0, 0, 0)).as_deref(),
        Some("minecraft:dirt")
    );
    assert_eq!(
        WorldEditWorld::block_state(&world, IVec3::new(1, 0, 0)).as_deref(),
        Some("minecraft:oak_planks")
    );

    let set_resp = exec(
        &mut service,
        player,
        "/cs set minecraft:stone",
        &AllowAll,
        &mut world,
    )
    .expect("cs set");
    assert_eq!(set_resp.blocks_changed, 4);
    assert_eq!(
        WorldEditWorld::block_state(&world, IVec3::new(0, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );

    exec(&mut service, player, "//undo", &AllowAll, &mut world).expect("undo cs set");
    assert_eq!(
        WorldEditWorld::block_state(&world, IVec3::new(0, 0, 0)).as_deref(),
        Some("minecraft:dirt")
    );
}

#[test]
fn dot_s_recalls_last_script_per_player_and_overrides_args() {
    let alice = "recall_alice";
    let bob = "recall_bob";
    clear_last_script(alice);
    clear_last_script(bob);

    let (mut service, _dir) = new_service(true);
    let mut world = MemoryWorld::new(common::WORLD);

    let err = exec(&mut service, alice, "/.s", &AllowAll, &mut world).unwrap_err();
    assert!(matches!(err, WorldEditError::Usage(_)));

    exec(&mut service, alice, "/cs echo first", &AllowAll, &mut world).expect("alice echo");

    let err = exec(&mut service, bob, "/.s", &AllowAll, &mut world).unwrap_err();
    assert!(matches!(err, WorldEditError::Usage(_)));

    let rerun = exec(&mut service, alice, "/.s", &AllowAll, &mut world).expect("alice rerun");
    assert_eq!(rerun.messages, vec!["first"]);

    let override_run = exec(
        &mut service,
        alice,
        "/.s second third",
        &AllowAll,
        &mut world,
    )
    .expect("override");
    assert_eq!(override_run.messages, vec!["second third"]);

    let persisted =
        exec(&mut service, alice, "/.s", &AllowAll, &mut world).expect("persisted args");
    assert_eq!(persisted.messages, vec!["second third"]);

    let bad = exec(
        &mut service,
        alice,
        "/cs does_not_exist",
        &AllowAll,
        &mut world,
    )
    .unwrap_err();
    assert!(matches!(bad, WorldEditError::NotFound(_)));

    let still_echo = exec(&mut service, alice, "/.s", &AllowAll, &mut world)
        .expect("failed script does not clobber last script");
    assert_eq!(still_echo.messages, vec!["second third"]);
}

#[test]
fn custom_script_hook_registration_and_completion() {
    let player = "hook_player";
    clear_last_script(player);
    let script_name = "parity_custom_hook";
    unregister_script(script_name);

    register_script(
        script_name,
        Arc::new(|ctx, args| {
            ctx.reply(format!("hook:{}", args.join(",")));
            Ok(())
        }),
    )
    .expect("register custom script");

    assert!(list_scripts().contains(&script_name.to_owned()));

    let (mut service, _dir) = new_service(true);
    let mut world = MemoryWorld::new(common::WORLD);

    let resp = exec(
        &mut service,
        player,
        "/cs parity_custom_hook a b",
        &AllowAll,
        &mut world,
    )
    .expect("run custom script");
    assert_eq!(resp.messages, vec!["hook:a,b"]);

    let rerun =
        exec(&mut service, player, "/.s x y", &AllowAll, &mut world).expect("rerun custom script");
    assert_eq!(rerun.messages, vec!["hook:x,y"]);

    let completions = service.complete(player, "/cs parity_custom", &AllowAll);
    assert!(completions.contains(&script_name.to_owned()));

    assert!(unregister_script(script_name));
    assert!(!unregister_script(script_name));
}

#[test]
fn cs_rejects_missing_name_and_path_traversal() {
    let player = "sandbox_player";
    clear_last_script(player);
    let (mut service, _dir) = new_service(true);
    let mut world = MemoryWorld::new(common::WORLD);

    assert!(matches!(
        exec(&mut service, player, "/cs", &AllowAll, &mut world),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        exec(&mut service, player, "/cs ../escape", &AllowAll, &mut world),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        exec(
            &mut service,
            player,
            "/cs dir/script",
            &AllowAll,
            &mut world
        ),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        exec(
            &mut service,
            player,
            "/cs dir\\script",
            &AllowAll,
            &mut world
        ),
        Err(WorldEditError::Usage(_))
    ));
}
