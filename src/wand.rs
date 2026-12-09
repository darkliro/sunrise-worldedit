//! The wooden-axe WorldEdit wand.

use glam::IVec3;

/// Which mouse button was used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickButton {
    Left,
    Right,
}

/// What a wand click asks the host to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WandAction {
    SetPos1(IVec3),
    SetPos2(IVec3),
    Ignored,
}

/// Per-player wand state.
#[derive(Clone, Debug)]
pub struct WandState {
    pub item_id: String,
    pub last_click_tick: u64,
    pub last_pos: Option<IVec3>,
    /// Whether the last click was a shift-click.
    pub shift: bool,
}

impl Default for WandState {
    fn default() -> Self {
        Self {
            item_id: "minecraft:wooden_axe".to_owned(),
            last_click_tick: 0,
            last_pos: None,
            shift: false,
        }
    }
}

impl WandState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `item` is the wand. Both `minecraft:wooden_axe` and the bare
    /// `wooden_axe` are accepted, whichever direction the namespace is on.
    pub fn is_wand_item(&self, item: &str) -> bool {
        if item.eq_ignore_ascii_case(&self.item_id) {
            return true;
        }
        local_name(item).eq_ignore_ascii_case(local_name(&self.item_id))
    }

    pub fn click(&mut self, button: ClickButton, pos: IVec3, shift: bool, tick: u64) -> WandAction {
        self.last_click_tick = tick;
        self.last_pos = Some(pos);
        self.shift = shift;
        match button {
            ClickButton::Left => WandAction::SetPos1(pos),
            ClickButton::Right => WandAction::SetPos2(pos),
        }
    }
}

/// The part of an item id after an optional namespace.
fn local_name(item: &str) -> &str {
    item.rsplit_once(':').map_or(item, |(_, local)| local)
}
