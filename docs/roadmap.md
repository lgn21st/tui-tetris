# Roadmap

Keep the following checks in place as the runtime evolves.

- Exercise restart plus lock in one step, multi-command TCP batches and
  observer shutdown with `cargo test --workspace`.
- Run the 200-episode closed loop after lifecycle changes with
  `cargo test --test adapter_closed_loop_test closed_loop_long_run_200_episodes -- --ignored --exact`.

Remaining renderer work (`docs/kitty-graphics.md`)

- Keep the allocation and Criterion gates green; `cargo bench` +
  `python3 scripts/bench_gate.py` cover the playfield layers too
- The side panel needs 12 columns beside the frame (49 columns for the default
  22-column frame). Below that it is skipped with a one-line stderr hint; a
  compact fallback would make narrow terminals usable
- Optional polish: a per-mino sprite atlas (~90 B per move instead of 0.4 KB) if
  the motion layer's bandwidth ever matters again, `U=1` Unicode placeholders if
  the well ever paints into a scrolling region, and protocol animation frames
  (`a=f`) for landing effects

Deliberately not done:

- Sub-cell fall interpolation and a per-mino sprite atlas. Arcade Tetris moves a
  piece one whole row per gravity tick, and the layered image can already place
  the piece at any pixel offset if that ever changes; interpolating also costs
  ~16 retransmissions a second instead of one per row
- Cell-based rendering stays removed; there is no fallback path to maintain

Validate:

```bash
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo bench && python3 scripts/bench_gate.py
python3 scripts/kitty_smoke_test.py --expect-square-minos
```
