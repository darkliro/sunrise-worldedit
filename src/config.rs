//! Runtime configuration for the WorldEdit service.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::command::registry::is_known_permission;
use crate::error::{Result, WorldEditError};
use crate::world::{PermissionCheck, PlatformCapabilities};

const DEFAULT_SNAPSHOT_LIMIT: usize = 64;
const DEFAULT_CHUNK_LOAD_TIMEOUT_TICKS: u64 = 200;
const DEFAULT_SCRIPT_TIMEOUT_MS: u64 = 250;
const MAX_SCRIPT_TIMEOUT_MS: u64 = 60_000;

fn default_snapshot_dir() -> PathBuf {
    PathBuf::from("snapshots")
}

fn default_snapshot_limit() -> usize {
    DEFAULT_SNAPSHOT_LIMIT
}

fn default_chunk_load_timeout_ticks() -> u64 {
    DEFAULT_CHUNK_LOAD_TIMEOUT_TICKS
}

fn default_script_timeout_ms() -> u64 {
    DEFAULT_SCRIPT_TIMEOUT_MS
}

fn default_selector() -> String {
    "cuboid".to_owned()
}

fn default_protection() -> String {
    "none".to_owned()
}

/// Everything a host can tune without recompiling.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldEditConfig {
    pub modules_dir: PathBuf,
    pub wand_item: String,
    pub history_limit: usize,
    pub max_volume: Option<u64>,
    pub budget_per_tick: usize,
    pub particle_interval: u32,
    pub default_expand: i32,
    pub fast: bool,
    /// Maximum number of entities copied by a clipboard or brush. `None` keeps
    /// the host's own limit (and leaves the entity capability off).
    #[serde(default)]
    pub max_entities: Option<u64>,
    /// Directory snapshots are written to, relative to the server folder.
    #[serde(default = "default_snapshot_dir")]
    pub snapshot_dir: PathBuf,
    /// Number of snapshots retained before the oldest is removed.
    #[serde(default = "default_snapshot_limit")]
    pub snapshot_limit: usize,
    /// How many ticks an edit waits for its chunks before failing.
    #[serde(default = "default_chunk_load_timeout_ticks")]
    pub chunk_load_timeout_ticks: u64,
    /// Group block writes per section instead of applying them one by one.
    #[serde(default = "default_true")]
    pub section_batching: bool,
    /// Advertise and accept WorldEditCUI selection updates.
    #[serde(default = "default_true")]
    pub cui: bool,
    /// Enable the native scripting facade.
    #[serde(default)]
    pub scripting: bool,
    /// Wall-clock limit for one script evaluation, clamped to a safe range.
    #[serde(default = "default_script_timeout_ms")]
    pub script_timeout_ms: u64,
    /// Block ids a pattern may place. Empty means every block is allowed.
    #[serde(default)]
    pub allowed_blocks: Vec<String>,
    /// Block ids a pattern may never place, even when allowed. Empty means no
    /// block is denied.
    #[serde(default)]
    pub disallowed_blocks: Vec<String>,
    /// Selection shape used before a player runs `//sel`.
    #[serde(default = "default_selector")]
    pub default_selector: String,
    /// Protection adapter name. `none` disables region/claim protection.
    #[serde(default = "default_protection")]
    pub protection: String,
    /// Per-player permission grants: player name (or `*` for everyone) to the
    /// allowed nodes. `*` in the node list grants every node.
    #[serde(default)]
    pub permissions: BTreeMap<String, Vec<String>>,
}

fn default_true() -> bool {
    true
}

impl Default for WorldEditConfig {
    fn default() -> Self {
        Self {
            modules_dir: PathBuf::from("modules"),
            wand_item: "minecraft:wooden_axe".to_owned(),
            history_limit: 64,
            max_volume: None,
            budget_per_tick: 8192,
            particle_interval: 8,
            default_expand: 10,
            fast: false,
            max_entities: None,
            snapshot_dir: default_snapshot_dir(),
            snapshot_limit: DEFAULT_SNAPSHOT_LIMIT,
            chunk_load_timeout_ticks: DEFAULT_CHUNK_LOAD_TIMEOUT_TICKS,
            section_batching: true,
            cui: true,
            scripting: false,
            script_timeout_ms: DEFAULT_SCRIPT_TIMEOUT_MS,
            allowed_blocks: Vec::new(),
            disallowed_blocks: Vec::new(),
            default_selector: default_selector(),
            protection: default_protection(),
            permissions: BTreeMap::new(),
        }
    }
}

impl WorldEditConfig {
    /// The built-in defaults, also used for a missing configuration file.
    pub fn with_defaults() -> Self {
        Self::default()
    }

    /// Load a configuration file, falling back to the defaults when it is absent.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let input = match fs::read_to_string(path) {
            Ok(input) => input,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(WorldEditError::Io(error.to_string())),
        };
        let mut config = Self::from_toml(&input)?;
        config.validate();
        Ok(config)
    }

    /// Write the configuration atomically through a sibling temporary file.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|error| WorldEditError::Parse(error.to_string()))?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn from_toml(input: &str) -> Result<Self> {
        let mut config: Self =
            toml::from_str(input).map_err(|error| WorldEditError::Parse(error.to_string()))?;
        config.validate();
        Ok(config)
    }

    /// The capability families this configuration advertises to commands.
    ///
    /// Blocks are always available. Entities follow [`Self::max_entities`],
    /// snapshots follow [`Self::snapshot_limit`], chunk loading follows
    /// [`Self::chunk_load_timeout_ticks`], and batching, CUI and scripting use
    /// their explicit switches. The engine always models biomes, so there is no
    /// separate biome switch.
    pub fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            blocks: true,
            entities: self.max_entities.is_some(),
            biomes: true,
            chunk_loading: self.chunk_load_timeout_ticks > 0,
            batched_writes: self.section_batching,
            snapshots: self.snapshot_limit > 0,
            cui: self.cui,
            scripting: self.scripting,
        }
    }

    /// Whether a block state may be placed by a pattern or script.
    ///
    /// Names are compared without their `[...]` state properties and with a
    /// missing namespace read as `minecraft:`. A `*` matches any run of
    /// characters, so `minecraft:*` covers a namespace and `*` covers every
    /// block. A disallowed entry wins over an allowed entry; an empty allow
    /// list permits everything and an empty deny list denies nothing.
    pub fn block_allowed(&self, state: &str) -> bool {
        let state = normalize_block_name(state);
        if self
            .disallowed_blocks
            .iter()
            .any(|pattern| wildcard_match(&normalize_block_name(pattern), &state))
        {
            return false;
        }
        if self.allowed_blocks.is_empty() {
            return true;
        }
        self.allowed_blocks
            .iter()
            .any(|pattern| wildcard_match(&normalize_block_name(pattern), &state))
    }

    /// A permission checker backed by this configuration.
    pub fn permit(&self) -> ConfigPermit<'_> {
        ConfigPermit::new(self)
    }

    /// Whether `player` may use the command permission `node`.
    ///
    /// Unknown nodes are always rejected, even under a `*` grant, so a typo in
    /// a command's node cannot silently widen access. Grants are read from the
    /// player's list and the `*` list; a grant matches on `*`, on the exact
    /// node, or on a `prefix.*` wildcard.
    pub fn permission_allowed(&self, player: &str, node: &str) -> bool {
        if !is_known_permission(node) {
            return false;
        }
        [player, "*"].iter().any(|key| {
            self.permissions.get(*key).is_some_and(|grants| {
                grants
                    .iter()
                    .any(|grant| permission_grant_matches(grant.trim(), node))
            })
        })
    }

    /// Clamp values that have no meaningful zero or out-of-range form.
    fn validate(&mut self) {
        self.history_limit = self.history_limit.max(1);
        self.budget_per_tick = self.budget_per_tick.max(1);
        self.particle_interval = self.particle_interval.clamp(5, 10);
        if self.max_volume == Some(0) {
            self.max_volume = None;
        }
        self.snapshot_limit = self.snapshot_limit.max(1);
        self.chunk_load_timeout_ticks = self.chunk_load_timeout_ticks.max(1);
        self.script_timeout_ms = self.script_timeout_ms.clamp(1, MAX_SCRIPT_TIMEOUT_MS);
        self.default_selector = self.default_selector.trim().to_ascii_lowercase();
        if !matches!(
            self.default_selector.as_str(),
            "cuboid" | "sphere" | "cylinder"
        ) {
            self.default_selector = default_selector();
        }
    }
}

/// Permission checker backed by [`WorldEditConfig::permissions`] and validated
/// against the command registry.
#[derive(Clone, Copy, Debug)]
pub struct ConfigPermit<'a> {
    config: &'a WorldEditConfig,
}

impl<'a> ConfigPermit<'a> {
    pub fn new(config: &'a WorldEditConfig) -> Self {
        Self { config }
    }
}

impl PermissionCheck for ConfigPermit<'_> {
    fn allowed(&self, player: &str, node: &str) -> bool {
        self.config.permission_allowed(player, node)
    }
}

impl PermissionCheck for WorldEditConfig {
    fn allowed(&self, player: &str, node: &str) -> bool {
        self.permission_allowed(player, node)
    }
}

/// Whether one configured grant covers a permission node.
fn permission_grant_matches(grant: &str, node: &str) -> bool {
    grant == "*"
        || grant == node
        || (grant.ends_with(".*") && node.starts_with(&grant[..grant.len() - 1]))
}

/// Canonical form used for block-id comparisons: lowercase, no `[...]`
/// properties, a bare name in the `minecraft:` namespace, and `*` left alone.
fn normalize_block_name(value: &str) -> String {
    let value = value.trim();
    let base = value
        .split_once('[')
        .map_or(value, |(base, _)| base)
        .trim()
        .to_ascii_lowercase();
    if base == "*" || base.contains(':') {
        base
    } else {
        format!("minecraft:{base}")
    }
}

/// `*`-glob matching for ASCII block ids.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.as_bytes(), text.as_bytes());
    let (mut p, mut t) = (0, 0);
    let mut star = None;
    let mut resume = 0;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            resume = t;
        } else if let Some(star) = star {
            p = star + 1;
            resume += 1;
            t = resume;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}
