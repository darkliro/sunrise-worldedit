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
pub mod studio;
pub mod types;
pub mod visuals;
pub mod wand;
pub mod world;

pub use anvil_import::{
    Clipper, ImportedChunk, SoloWorld, auto_trim, clip_chunk, clip_selection, read_chunk,
};
pub use commands::{CommandOutcome, CommandResponse, Permit, WorldEditService, tokenize};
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
    BiomeClipboard, BiomeId, BlockChange, BlockMask, BlockPattern, BuiltinMaskContext, Clipboard,
    CuboidSelection, EditHistory, EntityId, EntitySnapshot, FlipAxis, HistoryDirection,
    HistoryEntry, MaskContext, MaskExpr, MaskTerm, ModularBlock, Nbt, ParsedState, PasteOptions,
    PlayerPose, Rotation, Rotation3, SelectionShape, SessionStore, StateTransform, StoredBlock,
    WeightedState, WorldId,
};
pub use visuals::{SelectionVisualizer, edge_points};
pub use wand::{ClickButton, WandAction, WandState};
pub use world::{
    AllowAll, AllowAllProtection, ChunkReadiness, MemoryWorld, MessageSink, ParticleSink,
    PermissionCheck, PlatformCapabilities, ProtectionCheck, WorldEditWorld, chunk_of,
};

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
    "sunrise.worldedit.copy",
    "sunrise.worldedit.cut",
    "sunrise.worldedit.paste",
    "sunrise.worldedit.rotate",
    "sunrise.worldedit.flip",
    "sunrise.worldedit.undo",
    "sunrise.worldedit.redo",
    "sunrise.worldedit.clearhistory",
    "sunrise.worldedit.limit",
    "sunrise.worldedit.fast",
    "sunrise.worldedit.module",
    "sunrise.worldedit.import",
    "sunrise.worldedit.studio",
];
