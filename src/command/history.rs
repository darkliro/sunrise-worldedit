//! History commands: undo, redo and clearing history.

use crate::editor::{apply_history_entry_mut, history_matches_world};
use crate::error::{Result, WorldEditError};
use crate::types::HistoryDirection;

use super::args::parse_count;
use super::context::CommandContext;
use super::registry::CommandSpec;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "//undo",
        &["/undo"],
        &["//undo [n]"],
        "sunrise.worldedit.undo",
        undo,
    ),
    CommandSpec::new(
        "//redo",
        &["/redo"],
        &["//redo [n]"],
        "sunrise.worldedit.redo",
        redo,
    ),
    CommandSpec::new(
        "//clearhistory",
        &["/clearhistory"],
        &["//clearhistory"],
        "sunrise.worldedit.clearhistory",
        clear_history,
    ),
];

fn undo(ctx: &mut CommandContext<'_>) -> Result<()> {
    undo_or_redo(ctx, true)
}

fn redo(ctx: &mut CommandContext<'_>) -> Result<()> {
    undo_or_redo(ctx, false)
}

fn undo_or_redo(ctx: &mut CommandContext<'_>, undo: bool) -> Result<()> {
    let command = if undo { "//undo" } else { "//redo" };
    let count = parse_count(ctx.args, command)?;
    let mut entries = 0usize;
    let mut blocks = 0usize;
    for _ in 0..count {
        let entry = if undo {
            ctx.service.sessions.history_mut(ctx.player).pop_undo()
        } else {
            ctx.service.sessions.history_mut(ctx.player).pop_redo()
        };
        let Some(mut entry) = entry else { break };
        if !history_matches_world(&entry, ctx.world) {
            return Err(WorldEditError::NotFound(format!(
                "history entry from {}",
                entry.world_id
            )));
        }
        let direction = if undo {
            HistoryDirection::Undo
        } else {
            HistoryDirection::Redo
        };
        let budget = ctx.service.engine.budget_per_tick;
        blocks += apply_history_entry_mut(ctx.world, &mut entry, direction, budget)?;
        if undo {
            ctx.service
                .sessions
                .history_mut(ctx.player)
                .push_redo(entry);
        } else {
            ctx.service
                .sessions
                .history_mut(ctx.player)
                .push_undo(entry);
        }
        entries += 1;
    }
    ctx.response.blocks_changed = blocks;
    if entries == 0 {
        ctx.reply(if undo {
            "Nothing to undo".to_owned()
        } else {
            "Nothing to redo".to_owned()
        });
    } else {
        ctx.reply(if undo {
            format!("Undid {blocks} blocks")
        } else {
            format!("Redid {blocks} blocks")
        });
    }
    Ok(())
}

fn clear_history(ctx: &mut CommandContext<'_>) -> Result<()> {
    ctx.service.sessions.history_mut(ctx.player).clear();
    ctx.service.pending.retain(|edit| edit.player != ctx.player);
    ctx.reply("History cleared");
    Ok(())
}
