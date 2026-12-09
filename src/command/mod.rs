//! The WorldEdit command tree: one module per command family plus the shared
//! registry, context and argument helpers.
//!
//! New families are pre-declared here so later work only touches its own
//! module. [`specs`] is the single registration point: every family exposes a
//! `COMMANDS` slice and the registry concatenates them once.

pub mod args;
pub mod biome;
pub mod brush;
pub mod chunk;
pub mod clipboard;
pub mod completion;
pub mod context;
pub mod entity;
pub mod flags;
pub mod general;
pub mod generation;
pub mod help;
pub mod history;
pub mod import;
pub mod limit;
pub mod module;
pub mod navigation;
pub mod region;
pub mod registry;
pub mod schematic;
pub mod scripting;
pub mod selection;
pub mod snapshot;
pub mod superpickaxe;
pub mod tool;
pub mod utility;

use registry::Command;

/// Every registered command, in registration order.
pub fn specs() -> Vec<&'static dyn Command> {
    let mut all: Vec<&'static dyn Command> = Vec::new();
    for family in [
        general::COMMANDS,
        selection::COMMANDS,
        region::COMMANDS,
        clipboard::COMMANDS,
        history::COMMANDS,
        schematic::COMMANDS,
        module::COMMANDS,
        import::COMMANDS,
        limit::COMMANDS,
        biome::COMMANDS,
        brush::COMMANDS,
        chunk::COMMANDS,
        entity::COMMANDS,
        generation::COMMANDS,
        navigation::COMMANDS,
        scripting::COMMANDS,
        snapshot::COMMANDS,
        superpickaxe::COMMANDS,
        tool::COMMANDS,
        utility::COMMANDS,
    ] {
        all.extend(family.iter().map(|spec| spec as &dyn Command));
    }
    all
}
