//! The command trait, the static registry and shared command metadata.
//!
//! Every command family contributes a `static COMMANDS: &[CommandSpec]` and
//! [`super::specs`] concatenates them once into the registry. Dispatch,
//! permissions, aliases, usages and completion all read from here, so a
//! command's metadata lives next to its handler.

use std::sync::OnceLock;

use crate::error::{Result, WorldEditError};
use crate::world::PermissionCheck;

use super::context::{CommandContext, CompletionContext};

/// A permission check used by the command tree.
pub trait Permit {
    fn allowed(&self, player: &str, node: &str) -> bool;
}

impl<T: PermissionCheck> Permit for T {
    fn allowed(&self, player: &str, node: &str) -> bool {
        PermissionCheck::allowed(self, player, node)
    }
}

/// What a command did, for the caller's feedback and metrics.
#[derive(Clone, Debug, Default)]
pub struct CommandResponse {
    pub messages: Vec<String>,
    pub blocks_changed: usize,
}

/// Compatibility alias kept for hosts that match on the outcome.
pub type CommandOutcome = CommandResponse;

/// One command in the tree.
pub trait Command: Send + Sync {
    /// The canonical spelling, for example `//set` or `/module`.
    fn name(&self) -> &'static str;

    /// Other spellings that resolve to this command.
    fn aliases(&self) -> &'static [&'static str] {
        &[]
    }

    /// Every documented usage form.
    fn usages(&self) -> &'static [&'static str];

    /// The permission node the caller must hold.
    fn permission(&self) -> &'static str;

    /// Run the command.
    fn execute(&self, ctx: &mut CommandContext<'_>) -> Result<CommandResponse>;

    /// Argument completions for an in-progress input.
    fn complete(&self, _ctx: &CompletionContext<'_>) -> Vec<String> {
        Vec::new()
    }
}

/// A registry entry: metadata plus a plain function pointer handler.
pub struct CommandSpec {
    name: &'static str,
    aliases: &'static [&'static str],
    usages: &'static [&'static str],
    permission: &'static str,
    handler: fn(&mut CommandContext<'_>) -> Result<()>,
    completer: Option<fn(&CompletionContext<'_>) -> Vec<String>>,
}

impl CommandSpec {
    pub const fn new(
        name: &'static str,
        aliases: &'static [&'static str],
        usages: &'static [&'static str],
        permission: &'static str,
        handler: fn(&mut CommandContext<'_>) -> Result<()>,
    ) -> Self {
        Self {
            name,
            aliases,
            usages,
            permission,
            handler,
            completer: None,
        }
    }

    pub const fn with_completion(
        mut self,
        completer: fn(&CompletionContext<'_>) -> Vec<String>,
    ) -> Self {
        self.completer = Some(completer);
        self
    }
}

impl Command for CommandSpec {
    fn name(&self) -> &'static str {
        self.name
    }

    fn aliases(&self) -> &'static [&'static str] {
        self.aliases
    }

    fn usages(&self) -> &'static [&'static str] {
        self.usages
    }

    fn permission(&self) -> &'static str {
        self.permission
    }

    fn execute(&self, ctx: &mut CommandContext<'_>) -> Result<CommandResponse> {
        (self.handler)(ctx)?;
        Ok(std::mem::take(ctx.response))
    }

    fn complete(&self, ctx: &CompletionContext<'_>) -> Vec<String> {
        match self.completer {
            Some(completer) => completer(ctx),
            None => Vec::new(),
        }
    }
}

static REGISTRY: OnceLock<Vec<&'static dyn Command>> = OnceLock::new();
static REGISTERED_PERMISSIONS: OnceLock<Vec<&'static str>> = OnceLock::new();

/// Every registered command, in family order.
pub fn commands() -> &'static [&'static dyn Command] {
    REGISTRY.get_or_init(super::specs)
}

/// Every permission node the command tree knows: command nodes plus
/// [`crate::PERMISSIONS`], sorted and deduplicated.
pub fn registered_permissions() -> &'static [&'static str] {
    REGISTERED_PERMISSIONS.get_or_init(|| {
        let mut nodes: Vec<&'static str> = commands()
            .iter()
            .map(|command| command.permission())
            .chain(crate::PERMISSIONS.iter().copied())
            .collect();
        nodes.sort_unstable();
        nodes.dedup();
        nodes
    })
}

/// Whether `node` names a registered command permission.
pub fn is_known_permission(node: &str) -> bool {
    registered_permissions().binary_search(&node).is_ok()
}

/// Find a command by its canonical name.
pub fn find(name: &str) -> Option<&'static dyn Command> {
    commands()
        .iter()
        .copied()
        .find(|command| command.name() == name)
}

/// Resolve any accepted spelling to its command.
pub fn resolve(raw: &str) -> Option<&'static dyn Command> {
    let canonical = canonical_command(raw);
    if let Some(command) = find(&canonical) {
        return Some(command);
    }
    commands().iter().copied().find(|command| {
        command
            .aliases()
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(raw.trim()))
    })
}

/// Whether a caller may use a canonical command.
pub fn can_use(permit: &dyn Permit, player: &str, command: &str) -> bool {
    find(command).is_some_and(|command| permit.allowed(player, command.permission()))
}

/// The permission node for a command, including the legacy `/studio` entry.
pub fn permission_for(command: &str) -> Option<&'static str> {
    if command == "/studio" {
        return Some("sunrise.worldedit.studio");
    }
    resolve(command).map(|command| command.permission())
}

/// The canonical spelling of a command: `//set`, `/module`, `/import`, `//schem`.
pub fn canonical_command(raw: &str) -> String {
    let raw = raw.trim().to_ascii_lowercase();
    if let Some(rest) = raw.strip_prefix("//") {
        return format!("//{rest}");
    }
    if let Some(rest) = raw.strip_prefix('/') {
        let rest = rest.to_ascii_lowercase();
        if matches!(rest.as_str(), "module" | "import" | "studio") {
            return format!("/{rest}");
        }
        let double = format!("//{rest}");
        if find(&double).is_some() {
            return double;
        }
        let single = format!("/{rest}");
        if find(&single).is_some() {
            return single;
        }
        return double;
    }
    match raw.as_str() {
        "module" | "import" | "studio" => format!("/{raw}"),
        _ => format!("//{raw}"),
    }
}

/// Every command the tree accepts, in the order the usage message lists them.
///
/// Kept in the original order so the "unknown command" message does not change.
pub const COMMAND_NAMES: &[&str] = &[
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

/// The usage error for an unknown or empty command.
pub fn unknown_command(command: &str) -> WorldEditError {
    let commands = COMMAND_NAMES.join(", ");
    if command.is_empty() {
        WorldEditError::Usage(format!("commands: {commands}"))
    } else {
        WorldEditError::Usage(format!("unknown command '{command}'; commands: {commands}"))
    }
}
