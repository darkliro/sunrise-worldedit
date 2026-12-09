//! Isolated Void workshop for building modular structures.

use std::{collections::HashMap, sync::RwLock};

use glam::IVec3;

use crate::error::{Result, WorldEditError};
use crate::modules::ModuleLibrary;
use crate::types::{ModularBlock, WorldId};

/// Y of the 3x3 reference platform.
pub const PLATFORM_LAYER: i32 = 64;
/// The official anchor above the centre of the platform.
pub const ANCHOR: IVec3 = IVec3::new(0, 65, 0);
/// The block the reference platform is made of.
pub const PLATFORM_BLOCK: &str = "minecraft:tinted_glass";
/// The edge length of the empty module `enter` starts a new session with.
pub const DEFAULT_MODULE_SIZE: i32 = 16;

#[derive(Clone, Debug)]
pub struct StudioSession {
    pub player: String,
    pub module: ModularBlock,
    pub dirty: bool,
    pub world_id: WorldId,
}

/// The gameplay-facing half of the studio: the host opens/closes a void level
/// and moves the player; the studio owns sessions and their modules.
pub trait StudioHost {
    fn open_void_level(&mut self, world_id: &str, seed: i64) -> Result<()>;
    fn close_level(&mut self, world_id: &str);
    fn teleport_player(&mut self, player: &str, pos: IVec3, yaw: f32, pitch: f32);
}

#[derive(Default)]
pub struct Studio {
    sessions: RwLock<HashMap<String, StudioSession>>,
}

impl Studio {
    pub fn new() -> Self {
        Self::default()
    }

    /// The studio world id for a player, sanitized to `[A-Za-z0-9_-]`.
    pub fn world_id_for(player: &str) -> WorldId {
        format!("sunrise:studio_{}", sanitize_player(player))
    }

    /// A deterministic world seed for a player's studio level.
    pub fn world_seed_for(player: &str) -> i64 {
        // FNV-1a: stable across runs and machines, unlike `DefaultHasher`.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in player.bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash as i64
    }

    pub fn begin(&self, player: &str, module: ModularBlock) -> StudioSession {
        let session = StudioSession {
            player: player.to_owned(),
            world_id: Self::world_id_for(player),
            module,
            dirty: false,
        };
        self.sessions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(player.to_owned(), session.clone());
        session
    }

    pub fn new_module(&self, player: &str, name: &str, size: IVec3) -> Result<()> {
        self.begin(player, ModularBlock::new(name, size));
        Ok(())
    }

    pub fn edit(&self, player: &str, module: &ModularBlock) -> Result<()> {
        self.begin(player, module.clone());
        Ok(())
    }

    pub fn session(&self, player: &str) -> Option<StudioSession> {
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(player)
            .cloned()
    }

    pub fn is_active(&self, player: &str) -> bool {
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(player)
    }

    /// Mark a player's session as having unsaved world edits.
    pub fn mark_dirty(&self, player: &str) -> bool {
        let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = sessions.get_mut(player) {
            session.dirty = true;
            true
        } else {
            false
        }
    }

    /// Replace a session's module with edits read back from the studio world.
    pub fn set_module(&self, player: &str, module: ModularBlock) -> Result<()> {
        let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get_mut(player)
            .ok_or_else(|| WorldEditError::NotFound(player.to_owned()))?;
        session.world_id = Self::world_id_for(player);
        session.module = module;
        session.dirty = true;
        Ok(())
    }

    pub fn save(&self, player: &str, library: &ModuleLibrary) -> Result<ModularBlock> {
        let mut sessions = self.sessions.write().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get_mut(player)
            .ok_or_else(|| WorldEditError::NotFound(player.to_owned()))?;
        library.save(&session.module)?;
        session.dirty = false;
        Ok(session.module.clone())
    }

    pub fn exit(&self, player: &str) -> Option<ModularBlock> {
        self.sessions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(player)
            .map(|session| session.module)
    }

    /// Open the player's studio level and return the active session, starting
    /// an empty 16x16x16 module named `name` when none exists yet.
    pub fn enter<H: StudioHost + ?Sized>(
        &self,
        host: &mut H,
        player: &str,
        name: &str,
    ) -> Result<StudioSession> {
        let world_id = Self::world_id_for(player);
        let existing = self.session(player);
        let session = existing.unwrap_or_else(|| StudioSession {
            player: player.to_owned(),
            world_id: world_id.clone(),
            module: ModularBlock::new(name, IVec3::splat(DEFAULT_MODULE_SIZE)),
            dirty: false,
        });
        host.open_void_level(&world_id, Self::world_seed_for(player))?;
        self.sessions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(player.to_owned(), session.clone());
        host.teleport_player(player, ANCHOR, 0.0, 0.0);
        Ok(session)
    }

    /// Close the player's studio level and drop the session.
    pub fn leave<H: StudioHost + ?Sized>(
        &self,
        host: &mut H,
        player: &str,
    ) -> Option<StudioSession> {
        let session = self
            .sessions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(player)?;
        host.close_level(&session.world_id);
        Some(session)
    }
}

/// Keep only `[A-Za-z0-9_-]` in a player name used inside a world id.
fn sanitize_player(player: &str) -> String {
    player
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// The 3x3 reference platform at `(0, 64, 0)`.
pub fn platform_blocks() -> Vec<(IVec3, String)> {
    let mut blocks = Vec::with_capacity(9);
    for z in -1..=1 {
        for x in -1..=1 {
            blocks.push((IVec3::new(x, PLATFORM_LAYER, z), PLATFORM_BLOCK.to_owned()));
        }
    }
    blocks
}

/// [`platform_blocks`] under the name the session flow uses.
pub fn platform_cells() -> Vec<(IVec3, String)> {
    platform_blocks()
}
