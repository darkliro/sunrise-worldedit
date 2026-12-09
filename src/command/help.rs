//! Usage and help text derived from registry metadata.

use super::registry;

/// The usage forms of a command, if it is registered.
pub fn usage(command: &str) -> Option<&'static [&'static str]> {
    registry::find(&registry::canonical_command(command)).map(|command| command.usages())
}

/// One line per registered command, listing its first usage form.
pub fn help_lines() -> Vec<String> {
    registry::commands()
        .iter()
        .map(|command| {
            command
                .usages()
                .first()
                .copied()
                .unwrap_or_else(|| command.name())
                .to_owned()
        })
        .collect()
}

/// All aliases registered for a command.
pub fn aliases(command: &str) -> &'static [&'static str] {
    registry::find(&registry::canonical_command(command))
        .map(|command| command.aliases())
        .unwrap_or(&[])
}
