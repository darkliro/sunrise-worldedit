//! `sunrise-worldedit`: a minimal, modular native WorldEdit engine.
//!
//! The crate is deliberately split in two layers:
//!
//! * [`types`], [`pattern`], [`editor`] and [`history`] are the pure editing
//!   engine. They speak canonical block-state strings and NBT, so they never
//!   depend on protocol ids and are easy to test.
//! * [`world`] is the boundary a server implements. [`commands`],
//!   [`visuals`] and [`wand`] drive the engine from player input.
//!
//! Structured builds live in [`modules`] and [`studio`]; solo `.mca` worlds are
//! read by [`anvil_import`].

#![forbid(unsafe_code)]

pub mod storage;

pub mod anvil_import;
pub mod command;
pub mod commands;
pub mod config;
pub mod editor;
pub mod error;
pub mod history;
pub mod model;
pub mod modules;
pub mod pattern;
pub mod schematic;
pub mod sdk_plugin;
pub mod studio;
pub mod types;
pub mod visuals;
pub mod wand;
pub mod world;

pub use anvil_import::{
    Clipper, ImportedChunk, SoloWorld, auto_trim, clip_chunk, clip_selection, read_chunk,
};
pub use commands::{CommandOutcome, CommandResponse, Permit, WorldEditService, tokenize};
pub use config::ConfigPermit;
pub use editor::{ChunkBatch, EditEngine, EditJob, apply_history_entry, build_history_changes};
pub use error::{Result, WorldEditError};
pub use history::{HistoryStore, replay_history};
pub use modules::{
    ModuleFormat, ModuleLibrary, decode_module, encode_module, inject_module_into_chunk,
    paste_module,
};
pub use pattern::{
    flip_state, mask_matches, parse_block_state, parse_mask, parse_pattern, rotate_state,
    transform_module,
};
pub use studio::{
    ANCHOR as STUDIO_ANCHOR, PLATFORM_LAYER as STUDIO_PLATFORM_Y, Studio, StudioSession,
    platform_blocks,
};
pub use types::{
    BiomeClipboard, BiomeId, BlockChange, BlockMask, BlockPattern, BuiltinMaskContext,
    ButcherFlags, Clipboard, CuboidSelection, EditHistory, EntityId, EntitySnapshot, FlipAxis,
    HistoryDirection, HistoryEntry, MaskContext, MaskExpr, MaskTerm, ModularBlock, Nbt,
    ParsedState, PasteOptions, PlacementMode, PlayerPose, PlayerSession, ReorderMode, Rotation,
    Rotation3, SelectionShape, SessionStore, StateTransform, StoredBlock, SuperPickaxeMode,
    SuperPickaxeState, ToolBinding, WeightedState, WorldId,
};
pub use visuals::{SelectionVisualizer, edge_points};
pub use wand::{ClickButton, WandAction, WandState};
pub use world::{
    AllowAll, AllowAllProtection, ChunkReadiness, MemoryWorld, MessageSink, ParticleSink,
    PermissionCheck, PlatformCapabilities, ProtectionCheck, WorldEditWorld, chunk_of,
};

pub use sdk_plugin::{WorldEditPlugin, WorldEditSdkService};

/// Every permission node the WorldEdit command tree uses.
pub const PERMISSIONS: &[&str] = &[
    "sunrise.worldedit.wand",
    "sunrise.worldedit.selection",
    "sunrise.worldedit.expand",
    "sunrise.worldedit.shift",
    "sunrise.worldedit.outset",
    "sunrise.worldedit.inset",
    "sunrise.worldedit.analysis",
    "sunrise.worldedit.set",
    "sunrise.worldedit.replace",
    "sunrise.worldedit.walls",
    "sunrise.worldedit.outline",
    "sunrise.worldedit.faces",
    "sunrise.worldedit.hollow",
    "sunrise.worldedit.overlay",
    "sunrise.worldedit.stack",
    "sunrise.worldedit.move",
    "sunrise.worldedit.region.center",
    "sunrise.worldedit.region.line",
    "sunrise.worldedit.region.naturalize",
    "sunrise.worldedit.region.smooth",
    "sunrise.worldedit.update",
    "sunrise.worldedit.generation.sphere",
    "sunrise.worldedit.generation.cylinder",
    "sunrise.worldedit.generation.cone",
    "sunrise.worldedit.generation.pyramid",
    "sunrise.worldedit.generation.shape",
    "sunrise.worldedit.generation.shape.biome",
    "sunrise.worldedit.fill",
    "sunrise.worldedit.fill.recursive",
    "sunrise.worldedit.drain",
    "sunrise.worldedit.fixwater",
    "sunrise.worldedit.fixlava",
    "sunrise.worldedit.removeabove",
    "sunrise.worldedit.removebelow",
    "sunrise.worldedit.removenear",
    "sunrise.worldedit.replacenear",
    "sunrise.worldedit.green",
    "sunrise.worldedit.snow",
    "sunrise.worldedit.thaw",
    "sunrise.worldedit.extinguish",
    "sunrise.worldedit.calc",
    "sunrise.worldedit.copy",
    "sunrise.worldedit.cut",
    "sunrise.worldedit.paste",
    "sunrise.worldedit.rotate",
    "sunrise.worldedit.flip",
    "sunrise.worldedit.clearclipboard",
    "sunrise.worldedit.revolve",
    "sunrise.worldedit.brush",
    "sunrise.worldedit.biome.info",
    "sunrise.worldedit.biome.list",
    "sunrise.worldedit.biome.set",
    "sunrise.worldedit.biome.replace",
    "sunrise.worldedit.chunk.info",
    "sunrise.worldedit.chunk.list",
    "sunrise.worldedit.chunk.delete",
    "sunrise.worldedit.undo",
    "sunrise.worldedit.redo",
    "sunrise.worldedit.clearhistory",
    "sunrise.worldedit.limit",
    "sunrise.worldedit.fast",
    "sunrise.worldedit.watchdog",
    "sunrise.worldedit.brush.options.mask",
    "sunrise.worldedit.brush.options.material",
    "sunrise.worldedit.brush.options.range",
    "sunrise.worldedit.brush.options.size",
    "sunrise.worldedit.brush.options.tracemask",
    "sunrise.worldedit.butcher",
    "sunrise.worldedit.generation.feature",
    "sunrise.worldedit.generation.forest",
    "sunrise.worldedit.generation.pumpkins",
    "sunrise.worldedit.generation.structure",
    "sunrise.worldedit.region.curve",
    "sunrise.worldedit.region.deform",
    "sunrise.worldedit.region.flora",
    "sunrise.worldedit.region.forest",
    "sunrise.worldedit.region.regen",
    "sunrise.worldedit.region.snowsmooth",
    "sunrise.worldedit.remove",
    "sunrise.worldedit.scripting.execute",
    "sunrise.worldedit.snapshot",
    "sunrise.worldedit.snapshot.restore",
    "sunrise.worldedit.superpickaxe",
    "sunrise.worldedit.tool",
    "sunrise.worldedit.tool.data-cycler",
    "sunrise.worldedit.tool.deltree",
    "sunrise.worldedit.tool.farwand",
    "sunrise.worldedit.tool.flood-fill",
    "sunrise.worldedit.tool.info",
    "sunrise.worldedit.tool.lrbuild",
    "sunrise.worldedit.tool.navwand",
    "sunrise.worldedit.tool.none",
    "sunrise.worldedit.tool.replacer",
    "sunrise.worldedit.tool.selwand",
    "sunrise.worldedit.tool.tree",
    "sunrise.worldedit.wand.toggle",
    "sunrise.worldedit.module",
    "sunrise.worldedit.import",
    "sunrise.worldedit.studio",
    "sunrise.worldedit.help",
    "sunrise.worldedit.version",
    "sunrise.worldedit.reload",
    "sunrise.worldedit.trace",
    "sunrise.worldedit.report",
    "sunrise.worldedit.tz",
    "sunrise.worldedit.cui",
    "sunrise.worldedit.timeout",
    "sunrise.worldedit.perf",
    "sunrise.worldedit.reorder",
    "sunrise.worldedit.drawsel",
    "sunrise.worldedit.world",
    "sunrise.worldedit.global-mask",
    "sunrise.worldedit.toggleplace",
    "sunrise.worldedit.placement",
    "sunrise.worldedit.searchitem",
    "sunrise.worldedit.registry",
    "sunrise.worldedit.navigation.unstuck",
    "sunrise.worldedit.navigation.ascend",
    "sunrise.worldedit.navigation.descend",
    "sunrise.worldedit.navigation.ceiling",
    "sunrise.worldedit.navigation.thru",
    "sunrise.worldedit.navigation.jumpto",
    "sunrise.worldedit.navigation.up",
];
