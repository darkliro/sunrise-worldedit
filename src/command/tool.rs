//! Tool binding and tool-option commands (`/tool`, `/tracemask`, `//`, etc.).

use crate::error::{Result, WorldEditError};
use crate::pattern::{parse_mask, parse_pattern};
use crate::types::ToolBinding;

use super::args::parse_i32;
use super::completion::{finish, push_prefix};
use super::context::{CommandContext, CompletionContext};
use super::region::tree_materials;
use super::registry::CommandSpec;

const HELD_TOOL_SLOT: &str = "held";
const OPTION_MASK_SLOT: &str = "option:mask";
const OPTION_MATERIAL_SLOT: &str = "option:material";
const OPTION_RANGE_SLOT: &str = "option:range";
const OPTION_SIZE_SLOT: &str = "option:size";

const MAX_FLOODFILL_RANGE: i32 = 100;
const MAX_STACKER_RANGE: i32 = 100;
const MAX_TOOL_RANGE: i32 = 500;
const MAX_TOOL_SIZE: i32 = 100;

const TOOL_SUBCOMMANDS: &[&str] = &[
    "cycler",
    "deltree",
    "farwand",
    "flood",
    "floodfill",
    "info",
    "lrbuild",
    "navwand",
    "none",
    "repl",
    "selwand",
    "stacker",
    "tree",
    "unbind",
];

const TREE_TYPES: &[&str] = &[
    "acacia", "azalea", "bigtree", "birch", "cherry", "crimson", "dark_oak", "jungle", "mangrove",
    "oak", "pine", "redwood", "spruce", "tree", "warped",
];

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(
        "/tool",
        &[],
        &[
            "/tool",
            "/tool none",
            "/tool unbind",
            "/tool info",
            "/tool tree [type]",
            "/tool repl <pattern>",
            "/tool cycler",
            "/tool floodfill <pattern> <range>",
            "/tool flood <pattern> <range>",
            "/tool deltree",
            "/tool farwand",
            "/tool lrbuild <primary> <secondary>",
            "/tool navwand",
            "/tool selwand",
            "/tool stacker [range] [mask]",
        ],
        "sunrise.worldedit.tool",
        tool_command,
    )
    .with_completion(complete_tool),
    CommandSpec::new(
        "/none",
        &[],
        &["/none"],
        "sunrise.worldedit.tool.none",
        none_alias,
    ),
    CommandSpec::new(
        "/info",
        &[],
        &["/info"],
        "sunrise.worldedit.tool.info",
        info_alias,
    ),
    CommandSpec::new(
        "/tree",
        &[],
        &["/tree [type]"],
        "sunrise.worldedit.tool.tree",
        tree_alias,
    )
    .with_completion(complete_tree),
    CommandSpec::new(
        "/repl",
        &[],
        &["/repl <pattern>"],
        "sunrise.worldedit.tool.replacer",
        repl_alias,
    ),
    CommandSpec::new(
        "/cycler",
        &[],
        &["/cycler"],
        "sunrise.worldedit.tool.data-cycler",
        cycler_alias,
    ),
    CommandSpec::new(
        "/floodfill",
        &["/flood", "//flood"],
        &["/floodfill <pattern> <range>"],
        "sunrise.worldedit.tool.flood-fill",
        floodfill_alias,
    ),
    CommandSpec::new(
        "/deltree",
        &[],
        &["/deltree"],
        "sunrise.worldedit.tool.deltree",
        deltree_alias,
    ),
    CommandSpec::new(
        "/farwand",
        &[],
        &["/farwand"],
        "sunrise.worldedit.tool.farwand",
        farwand_alias,
    ),
    CommandSpec::new(
        "/lrbuild",
        &["//lrbuild"],
        &["/lrbuild <primary> <secondary>"],
        "sunrise.worldedit.tool.lrbuild",
        lrbuild_alias,
    ),
    CommandSpec::new(
        "/navwand",
        &["//navwand"],
        &["/navwand"],
        "sunrise.worldedit.tool.navwand",
        navwand_alias,
    ),
    CommandSpec::new(
        "/selwand",
        &["//selwand"],
        &["/selwand"],
        "sunrise.worldedit.tool.selwand",
        selwand_alias,
    ),
    CommandSpec::new(
        "//",
        &["/,", "//,"],
        &["// [superPickaxe]"],
        "sunrise.worldedit.superpickaxe",
        superpickaxe_toggle,
    )
    .with_completion(complete_superpickaxe_toggle),
    CommandSpec::new(
        "/mask",
        &[],
        &["/mask [mask]"],
        "sunrise.worldedit.brush.options.mask",
        mask_command,
    ),
    CommandSpec::new(
        "/material",
        &["//material"],
        &["/material <pattern>"],
        "sunrise.worldedit.brush.options.material",
        material_command,
    ),
    CommandSpec::new(
        "/range",
        &[],
        &["/range <range>"],
        "sunrise.worldedit.brush.options.range",
        range_command,
    ),
    CommandSpec::new(
        "/size",
        &[],
        &["/size <size>"],
        "sunrise.worldedit.brush.options.size",
        size_command,
    ),
    CommandSpec::new(
        "/tracemask",
        &[],
        &["/tracemask [mask]"],
        "sunrise.worldedit.brush.options.tracemask",
        tracemask_command,
    ),
];

fn parse_bounded_positive(raw: &str, max: i32, usage: &str, label: &str) -> Result<i32> {
    let value = parse_i32(raw, usage)?;
    if value < 1 {
        return Err(WorldEditError::Usage(format!(
            "{label} must be at least 1; usage: {usage}"
        )));
    }
    if value > max {
        return Err(WorldEditError::Usage(format!(
            "{label} {value} exceeds maximum {max}"
        )));
    }
    Ok(value)
}

fn bind_tool(ctx: &mut CommandContext<'_>, kind: &str, args: Vec<String>) {
    let binding = ToolBinding {
        kind: kind.to_owned(),
        args: args.clone(),
    };
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .tool_bindings
        .insert(HELD_TOOL_SLOT.to_owned(), binding);
    if args.is_empty() {
        ctx.reply(format!("Tool bound to {kind}"));
    } else {
        ctx.reply(format!("Tool bound to {kind} ({})", args.join(" ")));
    }
}

fn unbind_tool(ctx: &mut CommandContext<'_>, args: &[String], usage: &str) -> Result<()> {
    if !args.is_empty() {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let removed = ctx
        .service
        .sessions
        .player_mut(ctx.player)
        .tool_bindings
        .remove(HELD_TOOL_SLOT);
    if removed.is_some() {
        ctx.reply("Tool unbound");
    } else {
        ctx.reply("No tool bound");
    }
    Ok(())
}

fn bind_no_arg_tool(
    ctx: &mut CommandContext<'_>,
    kind: &str,
    args: &[String],
    usage: &str,
) -> Result<()> {
    if !args.is_empty() {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    bind_tool(ctx, kind, Vec::new());
    Ok(())
}

fn bind_tree_tool(ctx: &mut CommandContext<'_>, args: &[String], usage: &str) -> Result<()> {
    if args.len() > 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let tree_type = args
        .first()
        .map(String::as_str)
        .unwrap_or("oak")
        .to_ascii_lowercase();
    let _ = tree_materials(&tree_type)?;
    bind_tool(ctx, "tree", vec![tree_type]);
    Ok(())
}

fn bind_repl_tool(ctx: &mut CommandContext<'_>, args: &[String], usage: &str) -> Result<()> {
    let [pattern] = args else {
        return Err(WorldEditError::Usage(usage.to_owned()));
    };
    let _ = parse_pattern(pattern)?;
    bind_tool(ctx, "repl", vec![pattern.clone()]);
    Ok(())
}

fn bind_floodfill_tool(ctx: &mut CommandContext<'_>, args: &[String], usage: &str) -> Result<()> {
    let [pattern, range_raw] = args else {
        return Err(WorldEditError::Usage(usage.to_owned()));
    };
    let _ = parse_pattern(pattern)?;
    let range = parse_bounded_positive(range_raw, MAX_FLOODFILL_RANGE, usage, "range")?;
    bind_tool(ctx, "floodfill", vec![pattern.clone(), range.to_string()]);
    Ok(())
}

fn bind_lrbuild_tool(ctx: &mut CommandContext<'_>, args: &[String], usage: &str) -> Result<()> {
    let [primary, secondary] = args else {
        return Err(WorldEditError::Usage(usage.to_owned()));
    };
    let _ = parse_pattern(primary)?;
    let _ = parse_pattern(secondary)?;
    bind_tool(ctx, "lrbuild", vec![primary.clone(), secondary.clone()]);
    Ok(())
}

fn bind_stacker_tool(ctx: &mut CommandContext<'_>, args: &[String], usage: &str) -> Result<()> {
    if args.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let range = match args.first() {
        Some(raw) => parse_bounded_positive(raw, MAX_STACKER_RANGE, usage, "range")?,
        None => 1,
    };
    let mut stored = vec![range.to_string()];
    if let Some(mask_raw) = args.get(1) {
        let _ = parse_mask(mask_raw)?;
        stored.push(mask_raw.clone());
    }
    bind_tool(ctx, "stacker", stored);
    Ok(())
}

fn tool_command(ctx: &mut CommandContext<'_>) -> Result<()> {
    let Some((sub, rest)) = ctx.args.split_first() else {
        let current = ctx
            .service
            .sessions
            .player(ctx.player)
            .and_then(|session| session.tool_bindings.get(HELD_TOOL_SLOT))
            .cloned();
        match current {
            Some(binding) if binding.args.is_empty() => {
                ctx.reply(format!("Current tool: {}", binding.kind));
            }
            Some(binding) => {
                ctx.reply(format!(
                    "Current tool: {} ({})",
                    binding.kind,
                    binding.args.join(" ")
                ));
            }
            None => {
                ctx.reply("No tool bound; use /tool <subcommand>");
            }
        }
        return Ok(());
    };

    match sub.to_ascii_lowercase().as_str() {
        "none" | "unbind" => unbind_tool(ctx, rest, "/tool none"),
        "info" => bind_no_arg_tool(ctx, "info", rest, "/tool info"),
        "tree" => bind_tree_tool(ctx, rest, "/tool tree [type]"),
        "repl" => bind_repl_tool(ctx, rest, "/tool repl <pattern>"),
        "cycler" => bind_no_arg_tool(ctx, "cycler", rest, "/tool cycler"),
        "floodfill" | "flood" => {
            bind_floodfill_tool(ctx, rest, "/tool floodfill <pattern> <range>")
        }
        "deltree" => bind_no_arg_tool(ctx, "deltree", rest, "/tool deltree"),
        "farwand" => bind_no_arg_tool(ctx, "farwand", rest, "/tool farwand"),
        "lrbuild" => bind_lrbuild_tool(ctx, rest, "/tool lrbuild <primary> <secondary>"),
        "navwand" => bind_no_arg_tool(ctx, "navwand", rest, "/tool navwand"),
        "selwand" => bind_no_arg_tool(ctx, "selwand", rest, "/tool selwand"),
        "stacker" => bind_stacker_tool(ctx, rest, "/tool stacker [range] [mask]"),
        other => Err(WorldEditError::Usage(format!(
            "unknown /tool subcommand '{other}'"
        ))),
    }
}

fn none_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    unbind_tool(ctx, &args, "/none")
}

fn info_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_no_arg_tool(ctx, "info", &args, "/info")
}

fn tree_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_tree_tool(ctx, &args, "/tree [type]")
}

fn repl_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_repl_tool(ctx, &args, "/repl <pattern>")
}

fn cycler_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_no_arg_tool(ctx, "cycler", &args, "/cycler")
}

fn floodfill_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_floodfill_tool(ctx, &args, "/floodfill <pattern> <range>")
}

fn deltree_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_no_arg_tool(ctx, "deltree", &args, "/deltree")
}

fn farwand_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_no_arg_tool(ctx, "farwand", &args, "/farwand")
}

fn lrbuild_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_lrbuild_tool(ctx, &args, "/lrbuild <primary> <secondary>")
}

fn navwand_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_no_arg_tool(ctx, "navwand", &args, "/navwand")
}

fn selwand_alias(ctx: &mut CommandContext<'_>) -> Result<()> {
    let args = ctx.args.to_vec();
    bind_no_arg_tool(ctx, "selwand", &args, "/selwand")
}

fn superpickaxe_toggle(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("// [superPickaxe]".to_owned()));
    }
    let next = match ctx.args.first().map(|arg| arg.to_ascii_lowercase()) {
        None => {
            !ctx.service
                .sessions
                .player_mut(ctx.player)
                .superpickaxe
                .enabled
        }
        Some(raw) => match raw.as_str() {
            "on" | "true" | "1" | "enable" => true,
            "off" | "false" | "0" | "disable" => false,
            _ => return Err(WorldEditError::Usage("// [on|off]".to_owned())),
        },
    };
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .superpickaxe
        .enabled = next;
    if next {
        ctx.reply("Super pickaxe enabled");
    } else {
        ctx.reply("Super pickaxe disabled");
    }
    Ok(())
}

fn mask_command(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("/mask [mask]".to_owned()));
    }
    let Some(raw) = ctx.args.first() else {
        ctx.service
            .sessions
            .player_mut(ctx.player)
            .tool_bindings
            .remove(OPTION_MASK_SLOT);
        ctx.reply("Tool mask cleared");
        return Ok(());
    };
    let _ = parse_mask(raw)?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .tool_bindings
        .insert(
            OPTION_MASK_SLOT.to_owned(),
            ToolBinding {
                kind: "mask".to_owned(),
                args: vec![raw.clone()],
            },
        );
    ctx.reply(format!("Tool mask set to {raw}"));
    Ok(())
}

fn material_command(ctx: &mut CommandContext<'_>) -> Result<()> {
    let [raw] = ctx.args else {
        return Err(WorldEditError::Usage("/material <pattern>".to_owned()));
    };
    let _ = parse_pattern(raw)?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .tool_bindings
        .insert(
            OPTION_MATERIAL_SLOT.to_owned(),
            ToolBinding {
                kind: "material".to_owned(),
                args: vec![raw.clone()],
            },
        );
    ctx.reply(format!("Tool material set to {raw}"));
    Ok(())
}

fn range_command(ctx: &mut CommandContext<'_>) -> Result<()> {
    let [raw] = ctx.args else {
        return Err(WorldEditError::Usage("/range <range>".to_owned()));
    };
    let range = parse_bounded_positive(raw, MAX_TOOL_RANGE, "/range <range>", "range")?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .tool_bindings
        .insert(
            OPTION_RANGE_SLOT.to_owned(),
            ToolBinding {
                kind: "range".to_owned(),
                args: vec![range.to_string()],
            },
        );
    ctx.reply(format!("Tool range set to {range}"));
    Ok(())
}

fn size_command(ctx: &mut CommandContext<'_>) -> Result<()> {
    let [raw] = ctx.args else {
        return Err(WorldEditError::Usage("/size <size>".to_owned()));
    };
    let size = parse_bounded_positive(raw, MAX_TOOL_SIZE, "/size <size>", "size")?;
    ctx.service
        .sessions
        .player_mut(ctx.player)
        .tool_bindings
        .insert(
            OPTION_SIZE_SLOT.to_owned(),
            ToolBinding {
                kind: "size".to_owned(),
                args: vec![size.to_string()],
            },
        );
    ctx.reply(format!("Tool size set to {size}"));
    Ok(())
}

fn tracemask_command(ctx: &mut CommandContext<'_>) -> Result<()> {
    if ctx.args.len() > 1 {
        return Err(WorldEditError::Usage("/tracemask [mask]".to_owned()));
    }
    let Some(raw) = ctx.args.first() else {
        ctx.service.sessions.player_mut(ctx.player).tracemask = None;
        ctx.reply("Trace mask cleared");
        return Ok(());
    };
    let mask = parse_mask(raw)?;
    ctx.service.sessions.player_mut(ctx.player).tracemask = Some(mask);
    ctx.reply(format!("Trace mask set to {raw}"));
    Ok(())
}

fn complete_tool(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, TOOL_SUBCOMMANDS, ctx.current);
    } else if ctx.arg_index == 1
        && ctx
            .tokens
            .get(1)
            .is_some_and(|sub| sub.eq_ignore_ascii_case("tree"))
    {
        push_prefix(&mut out, TREE_TYPES, ctx.current);
    }
    finish(out)
}

fn complete_tree(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, TREE_TYPES, ctx.current);
    }
    finish(out)
}

fn complete_superpickaxe_toggle(ctx: &CompletionContext<'_>) -> Vec<String> {
    let mut out = Vec::new();
    if ctx.arg_index == 0 {
        push_prefix(&mut out, &["off", "on"], ctx.current);
    }
    finish(out)
}
