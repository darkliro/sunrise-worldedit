//! Parity tests for the general/admin command family (MASTERPLAN 2.15).
//!
//! Every test uses its own player name because the module keeps per-player
//! session state (there is no `SessionStore` field for it yet) in a
//! process-wide map.

mod common;

use glam::IVec3;
use sunrise_worldedit::command::general;
use sunrise_worldedit::command::registry;
use sunrise_worldedit::command::registry::Command;
use sunrise_worldedit::*;

fn service() -> (WorldEditService, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    (WorldEditService::new(dir.path()), dir)
}

fn run(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    player: &str,
    command: &str,
) -> Result<Vec<String>> {
    let mut sink: Vec<String> = Vec::new();
    service
        .execute(player, command, &AllowAll, world, &mut sink)
        .map(|response| {
            let mut messages = response.messages;
            messages.extend(sink);
            messages
        })
}

fn ok(
    service: &mut WorldEditService,
    world: &mut MemoryWorld,
    player: &str,
    command: &str,
) -> String {
    match run(service, world, player, command) {
        Ok(messages) => messages.join("\n"),
        Err(error) => panic!("command {command:?} failed: {error}"),
    }
}

// ---------------------------------------------------------------------------
// Help and aliases
// ---------------------------------------------------------------------------

#[test]
fn help_lists_pages_and_resolves_command_details() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    let first = ok(&mut service, &mut world, "help_alice", "//help");
    assert!(first.contains("page 1/"), "first page was {first:?}");
    assert!(first.contains("//wand"), "first page was {first:?}");
    assert!(
        first.contains("Use //help <page>"),
        "footer missing: {first:?}"
    );

    let second = ok(&mut service, &mut world, "help_alice", "//help 2");
    assert!(second.contains("page 2/"), "second page was {second:?}");
    assert_ne!(first, second, "page 2 repeated page 1");

    let via_flag = ok(&mut service, &mut world, "help_alice", "//help -p 2");
    assert_eq!(second, via_flag, "-p and the positional page differ");

    let detail = ok(&mut service, &mut world, "help_alice", "//help set");
    assert!(detail.contains("Help for //set"), "detail was {detail:?}");
    assert!(detail.contains("//set <pattern>"), "detail was {detail:?}");
    assert!(
        detail.contains("sunrise.worldedit.set"),
        "permission missing: {detail:?}"
    );

    let subcommands = ok(
        &mut service,
        &mut world,
        "help_alice",
        "/worldedit help -s worldedit",
    );
    assert!(subcommands.contains("version"), "was {subcommands:?}");
    assert!(subcommands.contains("report"), "was {subcommands:?}");

    let through_worldedit = ok(
        &mut service,
        &mut world,
        "help_alice",
        "/worldedit help set",
    );
    assert_eq!(detail, through_worldedit);

    assert!(matches!(
        run(&mut service, &mut world, "help_alice", "//help 999"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            "help_alice",
            "//help nosuchcommand"
        ),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn aliases_resolve_without_changing_canonical_names() {
    for (alias, expected) in [
        ("/we", "//worldedit"),
        ("/worldedit", "//worldedit"),
        ("//we", "//worldedit"),
        ("/help", "//help"),
        ("/gmask", "//gmask"),
        ("//toggleplace", "//toggleplace"),
        ("/placement", "//placement"),
        ("//l", "//searchitem"),
        ("//search", "//searchitem"),
        ("/searchitem", "//searchitem"),
        ("/registry", "//registry"),
        ("/drawsel", "//drawsel"),
    ] {
        let resolved =
            registry::resolve(alias).unwrap_or_else(|| panic!("{alias} did not resolve"));
        assert_eq!(resolved.name(), expected, "{alias} resolved wrongly");
    }
}

#[test]
fn every_general_command_has_metadata_and_a_required_permission_node() {
    for command in general::COMMANDS {
        assert!(
            !command.usages().is_empty(),
            "{} has no usage",
            command.name()
        );
        assert!(
            !command.permission().is_empty(),
            "{} has no permission",
            command.name()
        );
        if command.name() != "//wand" {
            assert!(
                general::REQUIRED_PERMISSIONS.contains(&command.permission()),
                "{} uses {} which is missing from REQUIRED_PERMISSIONS",
                command.name(),
                command.permission()
            );
        }
        assert!(
            registry::find(command.name()).is_some(),
            "{} is not registered",
            command.name()
        );
    }
}

// ---------------------------------------------------------------------------
// /worldedit subcommands
// ---------------------------------------------------------------------------

#[test]
fn worldedit_version_reports_the_crate_version() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    for command in ["/worldedit version", "/worldedit ver"] {
        let version = ok(&mut service, &mut world, "version_alice", command);
        assert!(
            version.contains(env!("CARGO_PKG_VERSION")),
            "{command} was {version:?}"
        );
        assert!(version.contains("Sunrise"), "{command} was {version:?}");
    }
}

#[test]
fn worldedit_reload_and_cui_report_missing_capabilities() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    assert!(matches!(
        run(&mut service, &mut world, "cui_alice", "/worldedit reload"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));

    // Config advertises CUI, but MemoryWorld does not implement the handshake.
    assert!(matches!(
        run(&mut service, &mut world, "cui_alice", "/worldedit cui"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
    let disabled = ok(&mut service, &mut world, "cui_alice", "/worldedit cui off");
    assert!(disabled.contains("disabled"), "was {disabled:?}");
    let status = ok(&mut service, &mut world, "cui_alice", "/worldedit cui");
    assert!(status.contains("disabled"), "was {status:?}");
    assert!(matches!(
        run(&mut service, &mut world, "cui_alice", "/worldedit cui on"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            "cui_alice",
            "/worldedit cui maybe"
        ),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn worldedit_trace_tz_and_report_are_real() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);

    assert!(!general::trace_enabled("report_alice"));
    let on = ok(&mut service, &mut world, "report_alice", "/worldedit trace");
    assert!(on.contains("enabled"), "was {on:?}");
    assert!(general::trace_enabled("report_alice"));
    let off = ok(
        &mut service,
        &mut world,
        "report_alice",
        "/worldedit trace off",
    );
    assert!(off.contains("disabled"), "was {off:?}");
    assert!(!general::trace_enabled("report_alice"));
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            "report_alice",
            "/worldedit trace maybe"
        ),
        Err(WorldEditError::Usage(_))
    ));

    assert_eq!(general::timezone("report_alice"), None);
    ok(
        &mut service,
        &mut world,
        "report_alice",
        "/worldedit tz UTC",
    );
    assert_eq!(general::timezone("report_alice").as_deref(), Some("UTC"));
    ok(
        &mut service,
        &mut world,
        "report_alice",
        "/worldedit tz +02:30",
    );
    assert_eq!(general::timezone("report_alice").as_deref(), Some("+02:30"));
    ok(
        &mut service,
        &mut world,
        "report_alice",
        "/worldedit tz America/New_York",
    );
    assert_eq!(
        general::timezone("report_alice").as_deref(),
        Some("America/New_York")
    );
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            "report_alice",
            "/worldedit tz Bad!Zone"
        ),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, "report_alice", "/worldedit tz"),
        Err(WorldEditError::Usage(_))
    ));

    let report = ok(
        &mut service,
        &mut world,
        "report_alice",
        "/worldedit report",
    );
    assert!(report.contains("WorldEdit (Sunrise)"), "was {report:?}");
    assert!(report.contains("Capabilities:"), "was {report:?}");
    assert!(report.contains(common::WORLD), "was {report:?}");
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            "report_alice",
            "/worldedit report -p"
        ),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
}

#[test]
fn worldedit_without_a_subcommand_shows_usage() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let usage = ok(&mut service, &mut world, "we_alice", "/worldedit");
    assert!(usage.contains("/worldedit <help|version"), "was {usage:?}");
    assert!(matches!(
        run(&mut service, &mut world, "we_alice", "/worldedit nope"),
        Err(WorldEditError::Usage(_))
    ));
}

// ---------------------------------------------------------------------------
// Existing limit/fast behavior stays intact
// ---------------------------------------------------------------------------

#[test]
fn limit_and_fast_keep_their_existing_behavior() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "limit_alice";

    ok(&mut service, &mut world, player, "//limit 100");
    assert_eq!(service.limit, Some(100));
    assert_eq!(service.engine.max_volume, Some(100));

    service.set_selection(
        player,
        common::selection(IVec3::ZERO, IVec3::new(10, 10, 10)),
    );
    assert!(matches!(
        run(&mut service, &mut world, player, "//set stone"),
        Err(WorldEditError::LimitExceeded { .. })
    ));

    ok(&mut service, &mut world, player, "//limit 0");
    assert_eq!(service.limit, None);
    assert_eq!(service.engine.max_volume, None);

    let before = service.fast;
    let reply = ok(&mut service, &mut world, player, "//fast");
    assert_eq!(service.fast, !before);
    assert_eq!(service.config.fast, service.fast);
    assert!(reply.contains("Fast mode"), "was {reply:?}");
}

// ---------------------------------------------------------------------------
// timeout / perf / reorder
// ---------------------------------------------------------------------------

#[test]
fn timeout_sets_a_bounded_evaluation_timeout() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "timeout_alice";

    let set = ok(&mut service, &mut world, player, "//timeout 20");
    assert!(set.contains("20 ticks"), "was {set:?}");
    assert_eq!(service.config.script_timeout_ms, 1_000);
    assert_eq!(general::timeout_ticks(player), Some(20));

    let shown = ok(&mut service, &mut world, player, "//timeout");
    assert!(shown.contains("20 ticks"), "was {shown:?}");

    let reset = ok(&mut service, &mut world, player, "//timeout 0");
    assert!(reset.contains("default"), "was {reset:?}");
    assert_eq!(general::timeout_ticks(player), None);

    assert!(matches!(
        run(&mut service, &mut world, player, "//timeout soon"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//timeout 1201"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//timeout 1 2"),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn perf_reports_engine_statistics_and_refuses_unknown_side_effects() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "perf_alice";

    let report = ok(&mut service, &mut world, player, "//perf");
    assert!(report.contains("budget_per_tick="), "was {report:?}");
    assert!(report.contains("pending_edits=0"), "was {report:?}");
    assert!(report.contains("Queued blocks:"), "was {report:?}");

    let info = ok(&mut service, &mut world, player, "//perf -h");
    assert!(info.contains("//perf reports"), "was {info:?}");

    assert!(matches!(
        run(&mut service, &mut world, player, "//perf block-update on"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
}

#[test]
fn reorder_validates_modes_and_reports_the_current_one() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "reorder_alice";

    assert_eq!(general::reorder_mode(player), "multi");
    ok(&mut service, &mut world, player, "//reorder multi");
    assert_eq!(general::reorder_mode(player), "multi");
    let shown = ok(&mut service, &mut world, player, "//reorder");
    assert!(shown.contains("multi"), "was {shown:?}");
    ok(&mut service, &mut world, player, "//reorder none");
    assert_eq!(general::reorder_mode(player), "none");
    ok(&mut service, &mut world, player, "//reorder fast");
    assert_eq!(general::reorder_mode(player), "fast");

    assert!(matches!(
        run(&mut service, &mut world, player, "//reorder sideways"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//reorder fast extra"),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn drawsel_toggles_the_selection_outline() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "drawsel_alice";
    service.set_selection(player, common::selection(IVec3::ZERO, IVec3::new(1, 1, 1)));
    assert!(service.visuals.selection(player).is_some());
    assert!(general::draw_selection(player));

    let off = ok(&mut service, &mut world, player, "//drawsel false");
    assert!(off.contains("disabled"), "was {off:?}");
    assert!(!general::draw_selection(player));
    assert!(service.visuals.selection(player).is_none());

    let on = ok(&mut service, &mut world, player, "//drawsel");
    assert!(on.contains("enabled"), "was {on:?}");
    assert!(general::draw_selection(player));
    assert!(service.visuals.selection(player).is_some());

    assert!(matches!(
        run(&mut service, &mut world, player, "//drawsel sometimes"),
        Err(WorldEditError::Usage(_))
    ));
}

// ---------------------------------------------------------------------------
// world / gmask / toggleplace / placement
// ---------------------------------------------------------------------------

#[test]
fn world_reports_the_current_world_and_refuses_a_switch() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "world_alice";

    let current = ok(&mut service, &mut world, player, "//world");
    assert!(current.contains(common::WORLD), "was {current:?}");
    let same = ok(&mut service, &mut world, player, "//world test:world");
    assert!(same.contains("Already in"), "was {same:?}");
    assert!(matches!(
        run(&mut service, &mut world, player, "//world other:world"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//world a b"),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn gmask_parses_stores_and_clears_the_global_mask() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "gmask_alice";

    assert!(general::global_mask(player).is_none());
    let set = ok(&mut service, &mut world, player, "//gmask stone,dirt");
    assert!(set.contains("Global mask set"), "was {set:?}");
    let mask = general::global_mask(player).expect("mask stored");
    assert!(mask.matches(&common::dp("minecraft:stone"), &world, 0));
    assert!(mask.matches(&common::dp("minecraft:dirt"), &world, 0));
    assert!(!mask.matches(&common::dp("minecraft:air"), &world, 0));

    let keyword = ok(&mut service, &mut world, player, "//gmask #solid");
    assert!(keyword.contains("#solid"), "was {keyword:?}");
    assert!(general::global_mask(player).is_some());

    let cleared = ok(&mut service, &mut world, player, "//gmask");
    assert!(cleared.contains("cleared"), "was {cleared:?}");
    assert!(general::global_mask(player).is_none());

    assert!(matches!(
        run(&mut service, &mut world, player, "//gmask ((("),
        Err(WorldEditError::Parse(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//gmask stone dirt"),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn placement_and_toggleplace_share_the_placement_setting() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "placement_alice";

    assert_eq!(general::placement_label(player), "player");

    ok(&mut service, &mut world, player, "//placement min");
    assert_eq!(general::placement_label(player), "min");

    ok(&mut service, &mut world, player, "//placement player 10 up");
    assert_eq!(general::placement_label(player), "player x10 toward up");

    ok(&mut service, &mut world, player, "//toggleplace");
    assert_eq!(general::placement_label(player), "pos1");
    ok(&mut service, &mut world, player, "//toggleplace");
    assert_eq!(general::placement_label(player), "player");

    assert!(matches!(
        run(&mut service, &mut world, player, "//placement nowhere"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//placement player 10"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            player,
            "//placement player 10 up north"
        ),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//placement player 0 up"),
        Err(WorldEditError::Usage(_))
    ));
}

// ---------------------------------------------------------------------------
// searchitem / registry
// ---------------------------------------------------------------------------

#[test]
fn searchitem_parses_flags_then_reports_the_missing_registry() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "search_alice";

    assert!(matches!(
        run(&mut service, &mut world, player, "//searchitem diamond"),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
    for command in [
        "//searchitem -b diamond",
        "//searchitem -i diamond",
        "//searchitem -p 2 diamond",
    ] {
        assert!(
            matches!(
                run(&mut service, &mut world, player, command),
                Err(WorldEditError::CapabilityUnavailable(_))
            ),
            "{command} should still reach the registry lookup"
        );
    }
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            player,
            "//searchitem -b -i diamond"
        ),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//searchitem"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            player,
            "//searchitem -p 0 diamond"
        ),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//searchitem -z diamond"),
        Err(WorldEditError::Usage(_))
    ));
}

#[test]
fn registry_validates_names_pages_and_reports_the_missing_source() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "registry_alice";

    assert!(matches!(
        run(
            &mut service,
            &mut world,
            player,
            "//registry blocks diamond"
        ),
        Err(WorldEditError::CapabilityUnavailable(_))
    ));
    assert!(matches!(
        run(
            &mut service,
            &mut world,
            player,
            "//registry unknown-registry"
        ),
        Err(WorldEditError::NotFound(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//registry blocks -p 0"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//registry"),
        Err(WorldEditError::Usage(_))
    ));
}

// ---------------------------------------------------------------------------
// Completion
// ---------------------------------------------------------------------------

#[test]
fn completion_covers_subcommands_pages_masks_and_registries() {
    let (mut service, dir) = service();
    std::fs::create_dir_all(dir.path().join("region")).expect("region dir");
    service.mounts.insert(
        "arena".to_owned(),
        SoloWorld::mount("arena", dir.path()).expect("mount"),
    );

    let complete = |service: &WorldEditService, input: &str| {
        service.complete("complete_alice", input, &AllowAll)
    };

    let commands = complete(&service, "//help ");
    assert!(commands.contains(&"//set".to_owned()), "was {commands:?}");
    let pages = complete(&service, "//help ");
    assert!(pages.contains(&"1".to_owned()), "was {pages:?}");

    let subcommands = complete(&service, "/worldedit ");
    assert!(
        subcommands.contains(&"version".to_owned()),
        "was {subcommands:?}"
    );
    assert!(
        subcommands.contains(&"report".to_owned()),
        "was {subcommands:?}"
    );
    let help_commands = complete(&service, "/worldedit help ");
    assert!(
        help_commands.contains(&"//set".to_owned()),
        "was {help_commands:?}"
    );

    let masks = complete(&service, "//gmask #");
    assert!(masks.contains(&"#solid".to_owned()), "was {masks:?}");
    assert!(masks.contains(&"#existing".to_owned()), "was {masks:?}");

    let placements = complete(&service, "//placement ");
    assert!(placements.contains(&"min".to_owned()), "was {placements:?}");
    let offsets = complete(&service, "//placement player 10 ");
    assert!(offsets.contains(&"up".to_owned()), "was {offsets:?}");

    let reorders = complete(&service, "//reorder ");
    assert!(reorders.contains(&"multi".to_owned()), "was {reorders:?}");

    let booleans = complete(&service, "//drawsel ");
    assert!(booleans.contains(&"true".to_owned()), "was {booleans:?}");

    let registries = complete(&service, "//registry ");
    assert!(
        registries.contains(&"blocks".to_owned()),
        "was {registries:?}"
    );

    let flags = complete(&service, "//searchitem -");
    assert!(flags.contains(&"-b".to_owned()), "was {flags:?}");

    let worlds = complete(&service, "//world ");
    assert!(worlds.contains(&"arena".to_owned()), "was {worlds:?}");
}

#[test]
fn watchdog_sets_reports_and_completes_hook_modes() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "watchdog_alice";

    assert_eq!(general::watchdog_mode(player), "active");
    let shown = ok(&mut service, &mut world, player, "//watchdog");
    assert!(shown.contains("active"), "was {shown:?}");

    let idle = ok(&mut service, &mut world, player, "/watchdog idle");
    assert!(idle.contains("idle"), "was {idle:?}");
    assert_eq!(general::watchdog_mode(player), "idle");

    let off = ok(&mut service, &mut world, player, "//watchdog off");
    assert!(off.contains("off"), "was {off:?}");
    assert_eq!(general::watchdog_mode(player), "off");

    ok(&mut service, &mut world, player, "//watchdog active");
    assert_eq!(general::watchdog_mode(player), "active");

    assert!(matches!(
        run(&mut service, &mut world, player, "//watchdog invalid"),
        Err(WorldEditError::Usage(_))
    ));
    assert!(matches!(
        run(&mut service, &mut world, player, "//watchdog active extra"),
        Err(WorldEditError::Usage(_))
    ));

    let completions = service.complete(player, "//watchdog ", &AllowAll);
    assert!(
        completions.contains(&"active".to_owned()),
        "was {completions:?}"
    );
    assert!(
        completions.contains(&"idle".to_owned()),
        "was {completions:?}"
    );
    assert!(
        completions.contains(&"off".to_owned()),
        "was {completions:?}"
    );
}

#[test]
fn session_store_persists_general_player_state() {
    use sunrise_worldedit::{PlacementMode, ReorderMode};

    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "session_alice";

    ok(&mut service, &mut world, player, "//gmask stone");
    ok(&mut service, &mut world, player, "//toggleplace");
    ok(&mut service, &mut world, player, "//reorder fast");
    ok(&mut service, &mut world, player, "//timeout 40");
    ok(&mut service, &mut world, player, "//drawsel false");

    let session = service
        .sessions
        .player(player)
        .expect("player session created");
    assert!(session.gmask.is_some());
    assert_eq!(session.placement_mode, PlacementMode::Pos1);
    assert_eq!(session.reorder_mode, ReorderMode::Fast);
    assert_eq!(session.timeout_ms, Some(2_000));
    assert!(!session.draw_selection);

    ok(&mut service, &mut world, player, "//gmask");
    ok(&mut service, &mut world, player, "//placement player");
    ok(&mut service, &mut world, player, "//timeout 0");
    ok(&mut service, &mut world, player, "//drawsel true");

    let session = service
        .sessions
        .player(player)
        .expect("player session still present");
    assert!(session.gmask.is_none());
    assert_eq!(session.placement_mode, PlacementMode::Player);
    assert_eq!(session.timeout_ms, None);
    assert!(session.draw_selection);
}

#[test]
fn undo_redo_clearhistory_and_fast_cover_history_lifecycle() {
    let (mut service, _dir) = service();
    let mut world = MemoryWorld::new(common::WORLD);
    let player = "history_alice";

    ok(&mut service, &mut world, player, "//pos1 0,0,0");
    ok(&mut service, &mut world, player, "//pos2 1,0,0");
    common::fill_air(
        &mut world,
        &common::selection(glam::IVec3::new(0, 0, 0), glam::IVec3::new(1, 0, 0)),
    );
    ok(&mut service, &mut world, player, "//set stone");
    assert_eq!(
        world.block_state(glam::IVec3::new(0, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );

    let undone = ok(&mut service, &mut world, player, "/undo");
    assert!(undone.contains("Undid"), "was {undone:?}");
    assert_eq!(
        world.block_state(glam::IVec3::new(0, 0, 0)).as_deref(),
        Some("minecraft:air")
    );

    let redone = ok(&mut service, &mut world, player, "/redo");
    assert!(redone.contains("Redid"), "was {redone:?}");
    assert_eq!(
        world.block_state(glam::IVec3::new(0, 0, 0)).as_deref(),
        Some("minecraft:stone")
    );

    let cleared = ok(&mut service, &mut world, player, "/clearhistory");
    assert!(cleared.contains("cleared"), "was {cleared:?}");
    let nothing = ok(&mut service, &mut world, player, "//undo");
    assert!(nothing.contains("Nothing to undo"), "was {nothing:?}");

    let fast_on = ok(&mut service, &mut world, player, "//fast");
    assert!(fast_on.contains("enabled"), "was {fast_on:?}");
    let fast_off = ok(&mut service, &mut world, player, "//fast");
    assert!(fast_off.contains("disabled"), "was {fast_off:?}");
}
