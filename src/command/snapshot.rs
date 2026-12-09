//! Snapshot commands: list, select and restore persistent world snapshots.

use crate::error::{Result, WorldEditError};
use crate::model::snapshot::{SnapshotMeta, SnapshotStore};
use crate::types::HistoryEntry;
use crate::world::WorldEditWorld;

use super::args::parse_i32;
use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "/restore",
        &["//restore"],
        &["/restore [snapshot]"],
        "sunrise.worldedit.snapshot.restore",
        restore,
    )
    .with_completion(complete_restore),
    CommandSpec::new(
        "/snapshot",
        &["/snap"],
        &[
            "/snapshot",
            "/snapshot list [-p <page>]",
            "/snapshot use <name>",
            "/snapshot sel <index>",
            "/snapshot before <date>",
            "/snapshot after <date>",
        ],
        "sunrise.worldedit.snapshot",
        snapshot,
    )
    .with_completion(complete_snapshot),
];

const PAGE_SIZE: usize = 10;

fn snapshot_store(world: &dyn WorldEditWorld) -> Result<&SnapshotStore> {
    world
        .snapshot_store()
        .ok_or_else(|| WorldEditError::CapabilityUnavailable("snapshot store".to_owned()))
}

fn resolve_snapshot<'a>(snapshots: &'a [SnapshotMeta], query: &str) -> Option<&'a SnapshotMeta> {
    if query.eq_ignore_ascii_case("latest") {
        return snapshots.iter().max_by_key(|meta| meta.id);
    }
    if let Some(found) = snapshots
        .iter()
        .filter(|meta| meta.name == query)
        .max_by_key(|meta| meta.id)
    {
        return Some(found);
    }
    if let Ok(id) = query.parse::<u64>() {
        return snapshots.iter().find(|meta| meta.id.get() == id);
    }
    None
}

fn parse_timestamp(raw: &str, usage: &str) -> Result<u64> {
    if let Ok(seconds) = raw.parse::<u64>() {
        return Ok(seconds);
    }
    let mut parts = raw.split('-');
    if let (Some(y), Some(m), Some(d), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
        && y.len() == 4
        && m.len() == 2
        && d.len() == 2
        && let (Ok(year), Ok(month), Ok(day)) =
            (y.parse::<i64>(), m.parse::<i64>(), d.parse::<i64>())
        && (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
    {
        let days = days_from_civil(year, month, day);
        if days >= 0 {
            return Ok(days as u64 * 86_400);
        }
    }
    Err(WorldEditError::Usage(format!(
        "invalid date '{raw}' (expected unix seconds or YYYY-MM-DD); usage: {usage}"
    )))
}

// Howard Hinnant's civil-to-days algorithm relative to 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn restore(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/restore [snapshot]";
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let world_id = ctx.world.world_id().to_owned();
    let selection = ctx.edit_selection(&world_id)?;
    ctx.check_volume(&selection)?;

    let (store_root, snapshots) = {
        let store = snapshot_store(ctx.world)?;
        (store.root().to_path_buf(), store.list()?)
    };

    let target = if let Some(query) = ctx.args.first() {
        resolve_snapshot(&snapshots, query)
            .cloned()
            .ok_or_else(|| WorldEditError::NotFound(format!("snapshot '{query}'")))?
    } else if let Some(selected) = ctx
        .sessions()
        .player(ctx.player)
        .and_then(|player| player.selected_snapshot.as_deref())
    {
        resolve_snapshot(&snapshots, selected)
            .cloned()
            .ok_or_else(|| WorldEditError::NotFound(format!("snapshot '{selected}'")))?
    } else {
        snapshots
            .iter()
            .max_by_key(|meta| meta.id)
            .cloned()
            .ok_or_else(|| WorldEditError::NotFound("no snapshots available".to_owned()))?
    };

    let store = SnapshotStore::new(store_root);
    let changes = store.restore_as(ctx.world, target.id, Some(&selection), ctx.player)?;
    let count = changes.len();
    if !changes.is_empty() {
        ctx.service
            .sessions
            .history_mut(ctx.player)
            .record(HistoryEntry {
                label: format!("restore {}", target.name),
                world_id,
                changes,
                entities: Vec::new(),
                biomes: Vec::new(),
            });
    }
    ctx.response.blocks_changed = count;
    ctx.reply(format!(
        "Restored {count} block(s) from snapshot '{}' (id={})",
        target.name, target.id
    ));
    Ok(())
}

fn snapshot(ctx: &mut CommandContext<'_>) -> Result<()> {
    let Some(sub) = ctx.args.first().map(String::as_str) else {
        let selected = ctx
            .sessions()
            .player(ctx.player)
            .and_then(|player| player.selected_snapshot.as_deref());
        match selected {
            Some(name) => ctx.reply(format!(
                "Selected snapshot: '{name}' (subcommands: list, use, sel, before, after)"
            )),
            None => ctx.reply(
                "No snapshot selected (subcommands: list, use, sel, before, after)".to_owned(),
            ),
        }
        return Ok(());
    };

    match sub.to_ascii_lowercase().as_str() {
        "list" => snapshot_list(ctx),
        "use" => snapshot_use(ctx),
        "sel" => snapshot_sel(ctx),
        "before" => snapshot_before(ctx),
        "after" => snapshot_after(ctx),
        other => Err(WorldEditError::Usage(format!(
            "unknown /snapshot subcommand '{other}'; expected list, use, sel, before or after"
        ))),
    }
}

fn snapshot_list(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/snapshot list [-p <page>]";
    let mut page = 1usize;
    let mut index = 1usize;
    while index < ctx.args.len() {
        match ctx.args[index].as_str() {
            "-p" => {
                index += 1;
                let raw = ctx
                    .args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                let value = parse_i32(raw, usage)?;
                if value < 1 {
                    return Err(WorldEditError::Usage(usage.to_owned()));
                }
                page = value as usize;
            }
            other => {
                return Err(WorldEditError::Usage(format!(
                    "unknown /snapshot list argument '{other}'; usage: {usage}"
                )));
            }
        }
        index += 1;
    }

    let snapshots = snapshot_store(ctx.world)?.list()?;
    if snapshots.is_empty() {
        ctx.reply("No snapshots available".to_owned());
        return Ok(());
    }

    let pages = snapshots.len().div_ceil(PAGE_SIZE);
    if page > pages {
        return Err(WorldEditError::Usage(format!(
            "page {page} is outside 1..={pages}"
        )));
    }
    let start = (page - 1) * PAGE_SIZE;
    let entries: Vec<String> = snapshots
        .iter()
        .enumerate()
        .skip(start)
        .take(PAGE_SIZE)
        .map(|(idx, meta)| {
            format!(
                "#{} {} (id={}, {}, t={})",
                idx + 1,
                meta.name,
                meta.id,
                meta.slot,
                meta.created_time
            )
        })
        .collect();
    ctx.reply(format!(
        "Snapshots (page {page}/{pages}): {}",
        entries.join(", ")
    ));
    Ok(())
}

fn snapshot_use(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/snapshot use <name>";
    if ctx.args.len() != 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let query = &ctx.args[1];
    let snapshots = snapshot_store(ctx.world)?.list()?;
    let meta = resolve_snapshot(&snapshots, query)
        .cloned()
        .ok_or_else(|| WorldEditError::NotFound(format!("snapshot '{query}'")))?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .selected_snapshot = Some(meta.name.clone());
    ctx.reply(format!(
        "Selected snapshot '{}' (id={}, t={})",
        meta.name, meta.id, meta.created_time
    ));
    Ok(())
}

fn snapshot_sel(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/snapshot sel <index>";
    if ctx.args.len() != 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let raw = &ctx.args[1];
    let index = parse_i32(raw, usage)?;
    if index < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let snapshots = snapshot_store(ctx.world)?.list()?;
    let meta = snapshots
        .get((index - 1) as usize)
        .cloned()
        .ok_or_else(|| {
            WorldEditError::NotFound(format!(
                "snapshot index {index} (available: 1..={})",
                snapshots.len()
            ))
        })?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .selected_snapshot = Some(meta.name.clone());
    ctx.reply(format!(
        "Selected snapshot #{index}: '{}' (id={})",
        meta.name, meta.id
    ));
    Ok(())
}

fn snapshot_before(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/snapshot before <date>";
    if ctx.args.len() != 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let raw = &ctx.args[1];
    let target = parse_timestamp(raw, usage)?;
    let snapshots = snapshot_store(ctx.world)?.list()?;
    let meta = snapshots
        .iter()
        .filter(|meta| meta.created_time < target)
        .max_by_key(|meta| (meta.created_time, meta.id))
        .cloned()
        .ok_or_else(|| WorldEditError::NotFound(format!("no snapshot before {raw}")))?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .selected_snapshot = Some(meta.name.clone());
    ctx.reply(format!(
        "Selected snapshot '{}' before {raw} (id={}, t={})",
        meta.name, meta.id, meta.created_time
    ));
    Ok(())
}

fn snapshot_after(ctx: &mut CommandContext<'_>) -> Result<()> {
    let usage = "/snapshot after <date>";
    if ctx.args.len() != 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let raw = &ctx.args[1];
    let target = parse_timestamp(raw, usage)?;
    let snapshots = snapshot_store(ctx.world)?.list()?;
    let meta = snapshots
        .iter()
        .filter(|meta| meta.created_time > target)
        .min_by_key(|meta| (meta.created_time, meta.id))
        .cloned()
        .ok_or_else(|| WorldEditError::NotFound(format!("no snapshot after {raw}")))?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .selected_snapshot = Some(meta.name.clone());
    ctx.reply(format!(
        "Selected snapshot '{}' after {raw} (id={}, t={})",
        meta.name, meta.id, meta.created_time
    ));
    Ok(())
}

fn complete_restore(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["latest"], ctx.current);
    }
    finish(out)
}

fn complete_snapshot(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(
            &mut out,
            &["after", "before", "list", "sel", "use"],
            ctx.current,
        );
    } else if let Some(sub) = ctx.tokens.get(1) {
        if sub.eq_ignore_ascii_case("list") && ctx.current.starts_with('-') {
            push_prefix(&mut out, &["-p"], ctx.current);
        } else if sub.eq_ignore_ascii_case("use") && ctx.arg_index == 1 {
            push_prefix(&mut out, &["latest"], ctx.current);
        }
    }
    finish(out)
}
