use criterion::{BatchSize, Criterion, black_box, criterion_group, criterion_main};
use std::io::{self, Write};
use tetris_adapter::adapter::server::build_observation;
use tetris_adapter_protocol::protocol::parse_message;
use tetris_core::core::{Board, GameSnapshot, GameState};
use tetris_core::types::{GameAction, PieceKind};
use tetris_session::engine::replay::transition_hash;
use tetris_session::engine::session::{SessionRuntime, StepInput};
use tetris_terminal::term::kitty::{KittySupport, WellGeometry, WellRenderer};
use tetris_terminal::term::{FrameBuffer, GameView, TerminalRenderer, Viewport, encode_diff_into};

#[derive(Default)]
struct BenchmarkWriter {
    bytes: usize,
    flushes: usize,
}

impl Write for BenchmarkWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        black_box(buf);
        self.bytes = self.bytes.wrapping_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushes = self.flushes.wrapping_add(1);
        black_box(self.flushes);
        Ok(())
    }
}

fn bench_tick(c: &mut Criterion) {
    let mut template = GameState::new(12345);
    template.start();

    c.bench_function("game_tick_16ms", |b| {
        // A long-lived state eventually reaches game-over, after which tick only
        // exercises its early-return guard. Clone setup is excluded from timing so
        // every sample measures an active, representative fixed-timestep update.
        b.iter_batched(
            || template.clone(),
            |mut state| {
                let changed = state.tick(black_box(16), false);
                black_box((&state, changed));
            },
            BatchSize::SmallInput,
        )
    });
}

fn bench_session_command_batch(c: &mut Criterion) {
    let template = SessionRuntime::new(12345);
    let input = StepInput::default().with_local(GameAction::MoveLeft);

    c.bench_function("session_command_batch_16ms", |b| {
        b.iter_batched(
            || template.clone(),
            |mut session| {
                let result = session.transition(&input);
                black_box((session.snapshot(), result.changed));
            },
            BatchSize::SmallInput,
        )
    });
}

fn bench_transition_hash(c: &mut Criterion) {
    let session = SessionRuntime::new(12345);
    c.bench_function("transition_hash", |b| {
        b.iter(|| {
            black_box(transition_hash(
                black_box(session.snapshot()),
                black_box(1),
                &[],
                &[],
            ))
        })
    });
}

fn bench_line_clear(c: &mut Criterion) {
    c.bench_function("clear_4_lines", |b| {
        b.iter(|| {
            let mut board = Board::new();
            // Fill bottom 4 rows
            for y in 16..20 {
                for x in 0..10 {
                    board.set(x, y, Some(PieceKind::I));
                }
            }
            board.clear_full_rows();
        })
    });
}

fn bench_snapshot_meta_into(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let mut snap = GameSnapshot::default();
    state.snapshot_board_into(&mut snap);

    c.bench_function("snapshot_meta_into", |b| {
        b.iter(|| {
            state.snapshot_meta_into(black_box(&mut snap));
        })
    });
}

fn bench_snapshot_board_into(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let mut snap = GameSnapshot::default();

    // Force a board change so board_id is non-zero.
    let _ = state.apply_action(GameAction::HardDrop);
    let _ = state.tick(1000, false);

    c.bench_function("snapshot_board_into", |b| {
        b.iter(|| {
            state.snapshot_board_into(black_box(&mut snap));
        })
    });
}

fn bench_build_observation_and_serialize(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);
    let mut buf: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut seq: u64 = 1;

    c.bench_function("build_observation+to_writer", |b| {
        b.iter(|| {
            seq = seq.wrapping_add(1);
            state.snapshot_meta_into(&mut snap);
            let obs = build_observation(seq, seq, &snap, &[]);
            buf.clear();
            serde_json::to_writer(&mut buf, &obs).unwrap();
            black_box(buf.len())
        })
    });
}

fn bench_build_observation_only(c: &mut Criterion) {
    // Measure observation build cost without JSON serialization noise.
    let mut state = GameState::new(12345);
    state.start();
    let mut snap = GameSnapshot::default();
    state.snapshot_board_into(&mut snap);
    state.snapshot_meta_into(&mut snap);
    let mut seq: u64 = 1;

    c.bench_function("build_observation_only", |b| {
        b.iter(|| {
            seq = seq.wrapping_add(1);
            state.snapshot_meta_into(&mut snap);
            let obs = build_observation(seq, seq, &snap, &[]);
            black_box(obs.state_hash);
        })
    });
}

fn bench_serialize_observation_to_writer(c: &mut Criterion) {
    // Measure serde_json serialization cost in isolation (single streaming client).
    let mut state = GameState::new(12345);
    state.start();
    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);

    let obs = build_observation(1, 1, &snap, &[]);
    let mut buf: Vec<u8> = Vec::with_capacity(16 * 1024);

    c.bench_function("serialize_observation_to_writer", |b| {
        b.iter(|| {
            buf.clear();
            serde_json::to_writer(&mut buf, black_box(&obs)).unwrap();
            black_box(buf.len())
        })
    });
}

fn bench_serialize_observation_to_writer_dynamic(c: &mut Criterion) {
    // Measure (snapshot_meta_into + build_observation + serde_json serialization) together,
    // matching the typical adapter emission path when the board is unchanged.
    let mut state = GameState::new(12345);
    state.start();
    let mut snap = GameSnapshot::default();
    state.snapshot_board_into(&mut snap);
    state.snapshot_meta_into(&mut snap);
    let mut seq: u64 = 1;
    let mut buf: Vec<u8> = Vec::with_capacity(16 * 1024);

    c.bench_function("serialize_observation_to_writer_dynamic", |b| {
        b.iter(|| {
            seq = seq.wrapping_add(1);
            state.snapshot_meta_into(&mut snap);
            let obs = build_observation(seq, seq, &snap, &[]);
            buf.clear();
            serde_json::to_writer(&mut buf, black_box(&obs)).unwrap();
            black_box(buf.len())
        })
    });
}

fn bench_render_into(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);
    let view = GameView::default();
    let viewport = Viewport::new(80, 24);
    let mut fb = FrameBuffer::new(viewport.width, viewport.height);

    c.bench_function("render_into", |b| {
        b.iter(|| {
            state.snapshot_meta_into(&mut snap);
            view.render_into(black_box(&snap), viewport, black_box(&mut fb));
        })
    });
}

fn bench_encode_diff_into(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let view = GameView::default();
    let viewport = Viewport::new(80, 24);

    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);

    let mut prev = FrameBuffer::new(viewport.width, viewport.height);
    let mut next = FrameBuffer::new(viewport.width, viewport.height);

    view.render_into(&snap, viewport, &mut prev);
    // Make a small change (advance tick) to get a realistic diff.
    let _ = state.tick(16, false);
    state.snapshot_meta_into(&mut snap);
    view.render_into(&snap, viewport, &mut next);

    let mut out: Vec<u8> = Vec::with_capacity(64 * 1024);

    c.bench_function("encode_diff_into", |b| {
        b.iter(|| {
            out.clear();
            encode_diff_into(&prev, &next, &mut out).unwrap();
            black_box(out.len())
        })
    });
}

fn bench_encode_diff_into_noop(c: &mut Criterion) {
    let viewport = Viewport::new(80, 24);
    let prev = FrameBuffer::new(viewport.width, viewport.height);
    let next = prev.clone();
    let mut out: Vec<u8> = Vec::with_capacity(64 * 1024);

    c.bench_function("encode_diff_into_noop", |b| {
        b.iter(|| {
            out.clear();
            encode_diff_into(&prev, &next, &mut out).unwrap();
            black_box(out.len())
        })
    });
}

fn bench_renderer_pipeline_noop(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let view = GameView::default();
    let viewport = Viewport::new(80, 24);
    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);
    let mut prev = FrameBuffer::new(viewport.width, viewport.height);
    let mut next = FrameBuffer::new(viewport.width, viewport.height);
    view.render_into(&snap, viewport, &mut prev);
    let mut out = Vec::with_capacity(64 * 1024);

    c.bench_function("renderer_pipeline_noop", |b| {
        b.iter(|| {
            out.clear();
            view.render_into(black_box(&snap), viewport, black_box(&mut next));
            encode_diff_into(&prev, &next, &mut out).unwrap();
            std::mem::swap(&mut prev, &mut next);
            black_box(out.len())
        })
    });
}

fn bench_renderer_pipeline_changed_frame(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let view = GameView::default();
    let viewport = Viewport::new(80, 24);
    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);
    let mut prev = FrameBuffer::new(viewport.width, viewport.height);
    let mut next = FrameBuffer::new(viewport.width, viewport.height);
    view.render_into(&snap, viewport, &mut prev);
    let mut out = Vec::with_capacity(64 * 1024);
    let mut move_left = true;

    c.bench_function("renderer_pipeline_changed_frame", |b| {
        b.iter(|| {
            let action = if move_left {
                GameAction::MoveLeft
            } else {
                GameAction::MoveRight
            };
            move_left = !move_left;
            black_box(state.apply_action(action));
            state.snapshot_meta_into(&mut snap);

            out.clear();
            view.render_into(black_box(&snap), viewport, black_box(&mut next));
            encode_diff_into(&prev, &next, &mut out).unwrap();
            std::mem::swap(&mut prev, &mut next);
            black_box(out.len())
        })
    });
}

fn bench_renderer_backend_noop(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let view = GameView::default();
    let viewport = Viewport::new(80, 24);
    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);
    let mut frame = FrameBuffer::new(viewport.width, viewport.height);
    view.render_into(&snap, viewport, &mut frame);
    let mut renderer = TerminalRenderer::with_writer(BenchmarkWriter::default());
    renderer.draw_swap(&mut frame).unwrap();

    c.bench_function("renderer_backend_noop", |b| {
        b.iter(|| {
            view.render_into(black_box(&snap), viewport, black_box(&mut frame));
            renderer.draw_swap(&mut frame).unwrap();
        })
    });
}

fn bench_renderer_backend_changed_frame(c: &mut Criterion) {
    let mut state = GameState::new(12345);
    state.start();
    let view = GameView::default();
    let viewport = Viewport::new(80, 24);
    let mut snap = GameSnapshot::default();
    state.snapshot_into(&mut snap);
    let mut frame = FrameBuffer::new(viewport.width, viewport.height);
    view.render_into(&snap, viewport, &mut frame);
    let mut renderer = TerminalRenderer::with_writer(BenchmarkWriter::default());
    renderer.draw_swap(&mut frame).unwrap();
    let mut move_left = true;

    c.bench_function("renderer_backend_changed_frame", |b| {
        b.iter(|| {
            let action = if move_left {
                GameAction::MoveLeft
            } else {
                GameAction::MoveRight
            };
            move_left = !move_left;
            black_box(state.apply_action(action));
            state.snapshot_meta_into(&mut snap);
            view.render_into(black_box(&snap), viewport, black_box(&mut frame));
            renderer.draw_swap(&mut frame).unwrap();
        })
    });
}

/// A mid-game well: a ragged stack plus a falling piece and its ghost.
fn kitty_bench_snapshot() -> GameSnapshot {
    let mut snap = GameSnapshot::default();
    for (y, row) in snap.board.iter_mut().enumerate() {
        let height = 19usize.saturating_sub(y / 2);
        for (x, cell) in row.iter_mut().enumerate().take(10) {
            let filled = y + height / 2 >= 8 && (x + y) % 7 != 0;
            *cell = if filled { (x % 7 + 1) as u8 } else { 0 };
        }
    }
    snap.active = Some(tetris_core::core::ActiveSnapshot {
        kind: PieceKind::T,
        rotation: tetris_core::types::Rotation::North,
        x: 3,
        y: 4,
    });
    snap.ghost_y = Some(12);
    snap
}

fn bench_kitty_board_layer(c: &mut Criterion) {
    let geometry = WellGeometry::new((20, 19), (160, 323));
    let mut snap = kitty_bench_snapshot();
    let mut well = WellRenderer::new(
        KittySupport {
            tmux_passthrough: false,
        },
        geometry,
    );
    let mut out = Vec::with_capacity(256 * 1024);
    well.sync(&snap, geometry, (19, 1), &mut out).unwrap();

    c.bench_function("kitty_board_layer_emit", |b| {
        b.iter(|| {
            // Alternate one settled cell: only the opaque board layer resends.
            snap.board[0][0] = if snap.board[0][0] == 0 { 1 } else { 0 };
            out.clear();
            black_box(
                well.sync(black_box(&snap), geometry, (19, 1), black_box(&mut out))
                    .unwrap(),
            );
            black_box(out.len());
        })
    });
}

fn bench_kitty_motion_layer(c: &mut Criterion) {
    let geometry = WellGeometry::new((20, 19), (160, 323));
    let mut snap = kitty_bench_snapshot();
    let mut well = WellRenderer::new(
        KittySupport {
            tmux_passthrough: false,
        },
        geometry,
    );
    let mut out = Vec::with_capacity(256 * 1024);
    well.sync(&snap, geometry, (19, 1), &mut out).unwrap();
    let mut y = 4i8;

    c.bench_function("kitty_motion_layer_emit", |b| {
        b.iter(|| {
            // One row of fall: only the transparent motion layer resends.
            y = if y > 14 { 4 } else { y + 1 };
            if let Some(active) = snap.active.as_mut() {
                active.y = y;
            }
            out.clear();
            black_box(
                well.sync(black_box(&snap), geometry, (19, 1), black_box(&mut out))
                    .unwrap(),
            );
            black_box(out.len());
        })
    });
}

fn bench_kitty_well_skip(c: &mut Criterion) {
    let geometry = WellGeometry::new((20, 19), (160, 323));
    let snap = kitty_bench_snapshot();
    let mut well = WellRenderer::new(
        KittySupport {
            tmux_passthrough: false,
        },
        geometry,
    );
    let mut out = Vec::with_capacity(256 * 1024);
    well.sync(&snap, geometry, (19, 1), &mut out).unwrap();
    out.clear();

    c.bench_function("kitty_well_skip", |b| {
        b.iter(|| {
            black_box(
                well.sync(black_box(&snap), geometry, (19, 1), black_box(&mut out))
                    .unwrap(),
            );
        })
    });
}

fn bench_parse_command_action(c: &mut Criterion) {
    // Representative action-mode command from tetris-ai.
    let json = r#"{"type":"command","seq":7,"ts":1730000001300,"mode":"action","actions":["rotateCw","moveLeft","hardDrop"]}"#;

    c.bench_function("parse_command_action", |b| {
        b.iter(|| {
            let msg = parse_message(black_box(json)).unwrap();
            black_box(msg)
        })
    });
}

criterion_group!(
    benches,
    bench_render_decision,
    bench_tick,
    bench_session_command_batch,
    bench_transition_hash,
    bench_line_clear,
    bench_snapshot_meta_into,
    bench_snapshot_board_into,
    bench_build_observation_and_serialize,
    bench_build_observation_only,
    bench_serialize_observation_to_writer,
    bench_serialize_observation_to_writer_dynamic,
    bench_render_into,
    bench_encode_diff_into,
    bench_encode_diff_into_noop,
    bench_renderer_pipeline_noop,
    bench_renderer_pipeline_changed_frame,
    bench_renderer_backend_noop,
    bench_renderer_backend_changed_frame,
    bench_kitty_board_layer,
    bench_kitty_motion_layer,
    bench_kitty_well_skip,
    bench_parse_command_action
);
criterion_main!(benches);

use tetris_terminal::term::{AdapterStatusView, RenderThrottle};
fn bench_render_decision(c: &mut Criterion) {
    let session = SessionRuntime::new(1);
    let adapter = AdapterStatusView {
        enabled: true,
        client_count: 1,
        controller_id: Some(1),
        streaming_count: 1,
        pid: 10,
        listen_addr: None,
    };
    let viewport = Viewport::new(80, 24);
    let mut throttle = RenderThrottle::new(250);
    c.bench_function("active_render_decision", |b| {
        b.iter(|| {
            black_box(&mut throttle).should_render(
                1,
                black_box(session.snapshot()),
                black_box(&adapter),
                black_box(viewport),
            )
        })
    });
}
