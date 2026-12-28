use tetris_core::core::GameSnapshot;
use tetris_terminal::term::{AdapterStatusView, RenderThrottle, Viewport};
fn adapter_view() -> AdapterStatusView {
    AdapterStatusView {
        enabled: true,
        client_count: 0,
        controller_id: None,
        streaming_count: 0,
        pid: 1,
        listen_addr: None,
    }
}

fn frame(step: u32, paused: bool) -> GameSnapshot {
    GameSnapshot {
        step_in_piece: step,
        paused,
        ..Default::default()
    }
}

#[test]
fn static_frames_track_hud_viewport_and_board_changes() {
    let mut t = RenderThrottle::new(250);
    let mut snapshot = frame(1, true);
    let mut status = adapter_view();
    assert!(t.should_render(0, &snapshot, &status, Viewport::new(80, 24)));
    status.client_count += 1;
    assert!(t.should_render(1, &snapshot, &status, Viewport::new(80, 24)));
    assert!(t.should_render(2, &snapshot, &status, Viewport::new(100, 30)));
    snapshot.board[0][0] = 1;
    assert!(t.should_render(3, &snapshot, &status, Viewport::new(100, 30)));
}

#[test]
fn render_throttle_renders_first_frame() {
    let mut t = RenderThrottle::new(250);
    assert!(t.should_render(0, &frame(1, true), &adapter_view(), Viewport::new(80, 24)));
}

#[test]
fn render_throttle_static_renders_on_change() {
    let mut t = RenderThrottle::new(250);
    assert!(t.should_render(0, &frame(1, true), &adapter_view(), Viewport::new(80, 24)));
    assert!(t.should_render(1, &frame(2, true), &adapter_view(), Viewport::new(80, 24)));
}

#[test]
fn render_throttle_static_throttles_when_unchanged() {
    let mut t = RenderThrottle::new(250);
    assert!(t.should_render(0, &frame(1, true), &adapter_view(), Viewport::new(80, 24)));
    assert!(!t.should_render(10, &frame(1, true), &adapter_view(), Viewport::new(80, 24)));
    assert!(!t.should_render(249, &frame(1, true), &adapter_view(), Viewport::new(80, 24)));
    assert!(t.should_render(250, &frame(1, true), &adapter_view(), Viewport::new(80, 24)));
}

#[test]
fn render_throttle_dynamic_always_renders() {
    let mut t = RenderThrottle::new(250);
    assert!(t.should_render(0, &frame(1, false), &adapter_view(), Viewport::new(80, 24)));
    assert!(t.should_render(1, &frame(1, false), &adapter_view(), Viewport::new(80, 24)));
    assert!(t.should_render(2, &frame(1, false), &adapter_view(), Viewport::new(80, 24)));
}

#[test]
fn entering_static_state_forces_immediate_frame_even_with_same_key() {
    let mut t = RenderThrottle::new(250);
    assert!(t.should_render(0, &frame(1, false), &adapter_view(), Viewport::new(80, 24)));
    assert!(t.should_render(1, &frame(1, true), &adapter_view(), Viewport::new(80, 24)));
}
