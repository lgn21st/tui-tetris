//! Kitty graphics for the opaque board, transparent motion layer and HUD previews.
//! Each image reuses its placement. The text pass draws the frame and labels.
//! See `docs/kitty-graphics.md` for geometry, transport and verification.

mod apc;
mod canvas;
mod capability;
mod well;

pub use apc::{BASE64_CHUNK, KittyEscapeWriter};
pub use canvas::{PixelCanvas, PixelFormat};
pub use capability::{KittySupport, detect, probe};
pub use well::{
    PREVIEW_COLS, PreviewRenderer, WellGeometry, WellRenderer, board_hash, motion_hash,
};

pub use crate::term::fb::Rgb;
pub use crate::term::game_view::WELL_BG;
