use super::{AdapterStatusView, Viewport};
use tetris_core::core::GameSnapshot;

#[derive(Debug, Clone)]
pub struct RenderThrottle {
    min_static_interval_ms: u64,
    last_render_ms: u64,
    last_static: Option<(GameSnapshot, AdapterStatusView, Viewport)>,
}

impl RenderThrottle {
    pub fn new(min_static_interval_ms: u64) -> Self {
        Self {
            min_static_interval_ms,
            last_render_ms: 0,
            last_static: None,
        }
    }

    /// Active frames always render. Compare immutable inputs only while static.
    pub fn should_render(
        &mut self,
        now_ms: u64,
        snapshot: &GameSnapshot,
        adapter: &AdapterStatusView,
        viewport: Viewport,
    ) -> bool {
        if !snapshot.paused && !snapshot.game_over {
            self.last_static = None;
            return true;
        }
        if let Some((prev, status, size)) = &self.last_static
            && size == &viewport
            && status == adapter
            && prev == snapshot
            && now_ms.saturating_sub(self.last_render_ms) < self.min_static_interval_ms
        {
            return false;
        }
        self.last_static = Some((*snapshot, *adapter, viewport));
        self.last_render_ms = now_ms;
        true
    }
}
