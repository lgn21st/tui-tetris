## Route Changes by Ownership

- `crates/tetris-core`: deterministic board, pieces, RNG, scoring, timing, actions, snapshots; keep free of terminal/network/serde/async dependencies.
- `crates/tetris-session`: single-owner `SessionRuntime`, fixed-step accounting, coherent snapshots, atomic placement and TTR2 replay.
- `crates/tetris-terminal` input: key mapping, DAS/ARR, repeat and key-release emulation.
- `crates/tetris-terminal` term: framebuffer, layout, render throttling, diff encoding, terminal writer boundary.
- `crates/tetris-adapter-protocol` owns wire types and parsing. `crates/tetris-adapter` owns TCP, the broker, queues, correlated replies and observation scheduling and projection.
- `src/runtime.rs` orchestrates interactive and live headless steps. Offline batches and replay call the session directly.
- `src/main.rs`: composition and fixed-step runners only; do not move rule logic here.
- `src/observe.rs`: remote observation client and presentation, not authoritative game state.

Change core behavior before adapting UI or protocol projections. Cross boundaries only for a necessary typed interface change.

## Preserve Runtime Invariants

- Keep core deterministic for equal seed, command sequence, and fixed-step timing.
- Keep logic steps at `TICK_MS = 16`; retain elapsed backlog and process at most eight catch-up steps per outer-loop iteration.
- Drain up to `MAX_COMMANDS_PER_STEP` inbound messages. Apply remote commands before local actions, tick once, then deliver results and schedule broadcasts.
- Refresh cached board data when either `episode_id` or `board_id` changes. Compare with a full projection after a restart and lock in one step.
- Keep `tick`, snapshot projection, input update, render, and other declared hot paths allocation-free after warm-up.
- Keep rendering snapshot-driven and diff-based; never mutate game rules from terminal code.
- Use saturating or explicitly checked arithmetic where long-running counters can overflow.
- Preserve atomic failure semantics for high-level commands.

## Synchronize Documentation

- Portable rule behavior: update `protocol/rules/` and `docs/feature-matrix.md`.
- Local timing or input behavior: update `docs/rules-spec.md` and `docs/feature-matrix.md`.
- Keep `docs/adapter.md` as the index. Document local behavior in `docs/adapter-tui-tetris.md` and portable changes in `protocol/adapter/`. Update `docs/feature-matrix.md` when capabilities change.
- Module ownership or runtime flow: update `docs/architecture.md`; update `docs/roadmap.md` only when current status or priorities change.
- User-visible or notable technical behavior: update `CHANGELOG.md`.

## Validate

Run targeted tests first. Before every commit run the complete Validate block in the repository’s `AGENTS.md`.

Useful targeted suites:

```bash
cargo test -p tetris-core
cargo test --test session_runtime_test --test replay_runtime_test
cargo test --test architecture_boundary_test
cargo test -p tetris-terminal --lib
cargo test --test render_throttle_test
cargo test --test term_game_view_test
cargo test --test adapter_acceptance_test
cargo test --test adapter_e2e_test
```

If TCP tests fail only because localhost binding is forbidden, rerun them in an environment that permits loopback sockets; do not reinterpret the permission error as a protocol failure.
