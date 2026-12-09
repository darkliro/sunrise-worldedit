//! Errors returned by the WorldEdit engine.

use glam::IVec3;

pub type Result<T, E = WorldEditError> = std::result::Result<T, E>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorldEditError {
    /// A pattern, mask, block state or command argument could not be parsed.
    Parse(String),
    /// A command was used without a selection.
    NoSelection,
    /// A clipboard operation ran without a clipboard.
    NoClipboard,
    /// A coordinate is outside the edited structure.
    OutOfBounds(IVec3),
    /// A block palette holds more than `u16::MAX` entries.
    PaletteFull,
    /// A palette index does not exist.
    InvalidPaletteIndex(u16),
    /// The structure has an invalid (zero or negative) size.
    InvalidSize(IVec3),
    /// I/O failure while reading or writing a module or region file.
    Io(String),
    /// A stored module has an unsupported format version.
    UnsupportedFormat(u32),
    /// An operation needs a loaded chunk.
    ChunkNotLoaded((i32, i32)),
    /// An edit job asked for chunks that are still loading and cannot wait
    /// (a read-only query run outside the tick loop, for example).
    ChunkPending(Vec<(i32, i32)>),
    /// An edit job waited for chunks past the configured deadline.
    ChunkTimeout { chunks: Vec<(i32, i32)> },
    /// The host can never make these chunks editable, with the reason per chunk.
    ChunkUnavailable(Vec<((i32, i32), String)>),
    /// The player lacks a permission node.
    PermissionDenied(String),
    /// A command argument is missing or malformed.
    Usage(String),
    /// The selection exceeds the configured edit limit.
    LimitExceeded { volume: u64, limit: u64 },
    /// The requested world/module/import does not exist.
    NotFound(String),
    /// A read-only mount rejected a mutation.
    ReadOnly(String),
    /// The host lacks a capability this command needs (entities, biomes, ...).
    CapabilityUnavailable(String),
}

impl std::fmt::Display for WorldEditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(message) => write!(f, "invalid WorldEdit argument: {message}"),
            Self::NoSelection => f.write_str("make a selection first (//wand or //pos1 //pos2)"),
            Self::NoClipboard => f.write_str("copy a selection first (//copy)"),
            Self::OutOfBounds(pos) => write!(f, "position {pos} is outside the edited area"),
            Self::PaletteFull => f.write_str("block palette holds more than 65535 states"),
            Self::InvalidPaletteIndex(index) => write!(f, "palette index {index} does not exist"),
            Self::InvalidSize(size) => write!(f, "invalid structure size {size}"),
            Self::Io(message) => write!(f, "I/O error: {message}"),
            Self::UnsupportedFormat(version) => {
                write!(f, "unsupported module format version {version}")
            }
            Self::ChunkNotLoaded((x, z)) => write!(f, "chunk ({x}, {z}) is not loaded"),
            Self::ChunkPending(chunks) => write!(
                f,
                "chunk {} is still loading; try again in a moment",
                format_chunks(chunks)
            ),
            Self::ChunkTimeout { chunks } => {
                write!(f, "chunk {} did not load in time", format_chunks(chunks))
            }
            Self::ChunkUnavailable(chunks) => {
                let details: Vec<String> = chunks
                    .iter()
                    .map(|((x, z), reason)| format!("({x}, {z}): {reason}"))
                    .collect();
                write!(
                    f,
                    "chunk {} cannot be edited: {}",
                    details.len(),
                    details.join("; ")
                )
            }
            Self::PermissionDenied(node) => write!(f, "missing permission {node}"),
            Self::Usage(message) => write!(f, "usage: {message}"),
            Self::LimitExceeded { volume, limit } => {
                write!(f, "selection volume {volume} exceeds the limit {limit}")
            }
            Self::NotFound(name) => write!(f, "{name} does not exist"),
            Self::ReadOnly(name) => write!(f, "{name} is mounted read-only"),
            Self::CapabilityUnavailable(capability) => {
                write!(f, "this server does not support {capability}")
            }
        }
    }
}

impl std::error::Error for WorldEditError {}

/// A short `(x, z), (x, z)` list for error messages, capped so a large
/// selection does not produce an unreadable message.
fn format_chunks(chunks: &[(i32, i32)]) -> String {
    const SHOWN: usize = 4;
    let mut text = chunks
        .iter()
        .take(SHOWN)
        .map(|(x, z)| format!("({x}, {z})"))
        .collect::<Vec<_>>()
        .join(", ");
    if chunks.len() > SHOWN {
        text.push_str(&format!(" and {} more", chunks.len() - SHOWN));
    }
    text
}

impl From<std::io::Error> for WorldEditError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value.to_string())
    }
}

impl From<postcard::Error> for WorldEditError {
    fn from(value: postcard::Error) -> Self {
        Self::Parse(value.to_string())
    }
}
