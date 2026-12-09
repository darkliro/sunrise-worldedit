//! Behavioral parity tests for all 30 WorldEdit tool command topics.

mod common;

use sunrise_worldedit::command::context::CommandContext;
use sunrise_worldedit::command::registry::{self, CommandResponse};
use sunrise_worldedit::{AllowAll, MemoryWorld, ToolBinding, WorldEditError, WorldEditService};

fn make_service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let service = WorldEditService::new(dir.path());
    (service, dir)
}

fn exec(service: &mut WorldEditService, world: &mut MemoryWorld, cmd: &str) -> Vec<String> {
    let mut sink = Vec::new();
    let res = service
        .execute("alice", cmd, &AllowAll, world, &mut sink)
        .unwrap_or_else(|err| panic!("command `{cmd}` failed: {err}"));
    res.messages
}

fn exec_err(service: &mut WorldEditService, world: &mut MemoryWorld, cmd: &str) -> WorldEditError {
    let mut sink = Vec::new();
    service
        .execute("alice", cmd, &AllowAll, world, &mut sink)
        .expect_err(&format!("expected `{cmd}` to fail"))
}

fn held_binding(service: &WorldEditService) -> Option<&ToolBinding> {
    service
        .sessions
        .player("alice")
        .and_then(|session| session.tool_bindings.get("held"))
}

fn option_binding<'a>(service: &'a WorldEditService, slot: &str) -> Option<&'a ToolBinding> {
    service
        .sessions
        .player("alice")
        .and_then(|session| session.tool_bindings.get(slot))
}

#[test]
fn tool_subcommands_bind_inspect_and_unbind() {
    let (mut service, _dir) = make_service();
    let mut world = MemoryWorld::new(common::WORLD);

    let msg = exec(&mut service, &mut world, "/tool");
    assert!(msg.iter().any(|m| m.contains("No tool bound")), "{msg:?}");

    exec(&mut service, &mut world, "/tool info");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "info".to_owned(),
            args: vec![],
        })
    );
    let msg = exec(&mut service, &mut world, "/tool");
    assert!(msg.iter().any(|m| m.contains("info")), "{msg:?}");

    exec(&mut service, &mut world, "/tool cycler");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("cycler")
    );

    exec(&mut service, &mut world, "/tool deltree");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("deltree")
    );

    exec(&mut service, &mut world, "/tool farwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("farwand")
    );

    exec(&mut service, &mut world, "/tool navwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("navwand")
    );

    exec(&mut service, &mut world, "/tool selwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("selwand")
    );

    exec(&mut service, &mut world, "/tool none");
    assert_eq!(held_binding(&service), None);

    exec(&mut service, &mut world, "/tool info");
    exec(&mut service, &mut world, "/tool unbind");
    assert_eq!(held_binding(&service), None);
}

#[test]
fn tool_parameterized_subcommands_validate_and_store_args() {
    let (mut service, _dir) = make_service();
    let mut world = MemoryWorld::new(common::WORLD);

    exec(&mut service, &mut world, "/tool tree");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "tree".to_owned(),
            args: vec!["oak".to_owned()],
        })
    );
    exec(&mut service, &mut world, "/tool tree birch");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "tree".to_owned(),
            args: vec!["birch".to_owned()],
        })
    );
    assert!(matches!(
        exec_err(&mut service, &mut world, "/tool tree bogus_tree"),
        WorldEditError::Usage(_)
    ));

    exec(&mut service, &mut world, "/tool repl stone");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "repl".to_owned(),
            args: vec!["stone".to_owned()],
        })
    );
    assert!(matches!(
        exec_err(&mut service, &mut world, "/tool repl"),
        WorldEditError::Usage(_)
    ));

    exec(&mut service, &mut world, "/tool floodfill stone 12");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "floodfill".to_owned(),
            args: vec!["stone".to_owned(), "12".to_owned()],
        })
    );
    exec(&mut service, &mut world, "/tool flood dirt 5");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "floodfill".to_owned(),
            args: vec!["dirt".to_owned(), "5".to_owned()],
        })
    );
    assert!(matches!(
        exec_err(&mut service, &mut world, "/tool floodfill stone 0"),
        WorldEditError::Usage(_)
    ));

    exec(&mut service, &mut world, "/tool lrbuild stone glass");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "lrbuild".to_owned(),
            args: vec!["stone".to_owned(), "glass".to_owned()],
        })
    );
    assert!(matches!(
        exec_err(&mut service, &mut world, "/tool lrbuild stone"),
        WorldEditError::Usage(_)
    ));

    exec(&mut service, &mut world, "/tool stacker");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "stacker".to_owned(),
            args: vec!["1".to_owned()],
        })
    );
    exec(&mut service, &mut world, "/tool stacker 4 stone");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "stacker".to_owned(),
            args: vec!["4".to_owned(), "stone".to_owned()],
        })
    );
    assert!(matches!(
        exec_err(&mut service, &mut world, "/tool unknown"),
        WorldEditError::Usage(_)
    ));
}

#[test]
fn top_level_deprecated_tool_aliases_match_tool_subcommands() {
    let (mut service, _dir) = make_service();
    let mut world = MemoryWorld::new(common::WORLD);

    exec(&mut service, &mut world, "/info");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("info")
    );

    exec(&mut service, &mut world, "/none");
    assert_eq!(held_binding(&service), None);

    exec(&mut service, &mut world, "/tree spruce");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "tree".to_owned(),
            args: vec!["spruce".to_owned()],
        })
    );

    exec(&mut service, &mut world, "/repl cobblestone");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "repl".to_owned(),
            args: vec!["cobblestone".to_owned()],
        })
    );

    exec(&mut service, &mut world, "/cycler");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("cycler")
    );

    exec(&mut service, &mut world, "/floodfill oak_planks 8");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "floodfill".to_owned(),
            args: vec!["oak_planks".to_owned(), "8".to_owned()],
        })
    );
    exec(&mut service, &mut world, "/flood sand 3");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "floodfill".to_owned(),
            args: vec!["sand".to_owned(), "3".to_owned()],
        })
    );

    exec(&mut service, &mut world, "/deltree");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("deltree")
    );

    exec(&mut service, &mut world, "/farwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("farwand")
    );

    exec(&mut service, &mut world, "/lrbuild stone dirt");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "lrbuild".to_owned(),
            args: vec!["stone".to_owned(), "dirt".to_owned()],
        })
    );
    exec(&mut service, &mut world, "//lrbuild glass sand");
    assert_eq!(
        held_binding(&service),
        Some(&ToolBinding {
            kind: "lrbuild".to_owned(),
            args: vec!["glass".to_owned(), "sand".to_owned()],
        })
    );

    exec(&mut service, &mut world, "/navwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("navwand")
    );
    exec(&mut service, &mut world, "//navwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("navwand")
    );

    exec(&mut service, &mut world, "/selwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("selwand")
    );
    exec(&mut service, &mut world, "//selwand");
    assert_eq!(
        held_binding(&service).map(|b| b.kind.as_str()),
        Some("selwand")
    );
}

#[test]
fn superpickaxe_toggle_and_tool_options_update_session_state() {
    let (mut service, _dir) = make_service();
    let mut world = MemoryWorld::new(common::WORLD);

    exec(&mut service, &mut world, "//");
    assert!(
        service
            .sessions
            .player("alice")
            .is_some_and(|s| s.superpickaxe.enabled)
    );
    exec(&mut service, &mut world, "/,");
    assert!(
        service
            .sessions
            .player("alice")
            .is_some_and(|s| !s.superpickaxe.enabled)
    );
    exec(&mut service, &mut world, "// on");
    assert!(
        service
            .sessions
            .player("alice")
            .is_some_and(|s| s.superpickaxe.enabled)
    );
    exec(&mut service, &mut world, "// off");
    assert!(
        service
            .sessions
            .player("alice")
            .is_some_and(|s| !s.superpickaxe.enabled)
    );
    assert!(matches!(
        exec_err(&mut service, &mut world, "// maybe"),
        WorldEditError::Usage(_)
    ));

    exec(&mut service, &mut world, "/mask stone");
    assert_eq!(
        option_binding(&service, "option:mask"),
        Some(&ToolBinding {
            kind: "mask".to_owned(),
            args: vec!["stone".to_owned()],
        })
    );
    exec(&mut service, &mut world, "/mask");
    assert_eq!(option_binding(&service, "option:mask"), None);

    exec(&mut service, &mut world, "/material granite");
    assert_eq!(
        option_binding(&service, "option:material"),
        Some(&ToolBinding {
            kind: "material".to_owned(),
            args: vec!["granite".to_owned()],
        })
    );
    exec(&mut service, &mut world, "//material diorite");
    assert_eq!(
        option_binding(&service, "option:material"),
        Some(&ToolBinding {
            kind: "material".to_owned(),
            args: vec!["diorite".to_owned()],
        })
    );

    exec(&mut service, &mut world, "/range 40");
    assert_eq!(
        option_binding(&service, "option:range"),
        Some(&ToolBinding {
            kind: "range".to_owned(),
            args: vec!["40".to_owned()],
        })
    );
    assert!(matches!(
        exec_err(&mut service, &mut world, "/range 0"),
        WorldEditError::Usage(_)
    ));

    let size_cmd = registry::find("/size").expect("/size registered");
    assert_eq!(
        size_cmd.permission(),
        "sunrise.worldedit.brush.options.size"
    );
    let mut sink = Vec::new();
    let mut response = CommandResponse::default();
    let args = vec!["6".to_owned()];
    let mut ctx = CommandContext {
        player: "alice",
        args: &args,
        service: &mut service,
        world: &mut world,
        out: &mut sink,
        response: &mut response,
    };
    size_cmd.execute(&mut ctx).expect("/size 6 succeeds");
    assert_eq!(
        option_binding(&service, "option:size"),
        Some(&ToolBinding {
            kind: "size".to_owned(),
            args: vec!["6".to_owned()],
        })
    );
    let mut sink = Vec::new();
    let mut response = CommandResponse::default();
    let bad_args = vec!["0".to_owned()];
    let mut ctx = CommandContext {
        player: "alice",
        args: &bad_args,
        service: &mut service,
        world: &mut world,
        out: &mut sink,
        response: &mut response,
    };
    assert!(matches!(
        size_cmd.execute(&mut ctx),
        Err(WorldEditError::Usage(_))
    ));

    exec(&mut service, &mut world, "/tracemask stone");
    assert!(
        service
            .sessions
            .player("alice")
            .is_some_and(|s| s.tracemask.is_some())
    );
    exec(&mut service, &mut world, "/tracemask");
    assert!(
        service
            .sessions
            .player("alice")
            .is_some_and(|s| s.tracemask.is_none())
    );
}

#[test]
fn tool_completions_cover_subcommands_tree_types_and_toggle() {
    let (service, _dir) = make_service();

    let subs = service.complete("alice", "/tool ", &AllowAll);
    assert!(subs.contains(&"cycler".to_owned()), "{subs:?}");
    assert!(subs.contains(&"stacker".to_owned()), "{subs:?}");
    assert!(subs.contains(&"unbind".to_owned()), "{subs:?}");

    let trees = service.complete("alice", "/tool tree s", &AllowAll);
    assert!(trees.contains(&"spruce".to_owned()), "{trees:?}");

    let top_trees = service.complete("alice", "/tree b", &AllowAll);
    assert!(top_trees.contains(&"birch".to_owned()), "{top_trees:?}");

    let toggle = service.complete("alice", "// ", &AllowAll);
    assert_eq!(toggle, vec!["off".to_owned(), "on".to_owned()]);
}
