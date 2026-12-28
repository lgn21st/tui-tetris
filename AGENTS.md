# tui-tetris

Rust terminal game with deterministic simulation and external AI control.

## Ownership

Follow `docs/architecture.md`. Import APIs from their owning crate. Do not reexport dependency layers.

- `tetris-core` owns rules, board, pieces, RNG, scoring, timing and snapshot projection. Keep terminal, network, serde, async and wall-clock dependencies out.
- `tetris-session` owns fixed-step accounting, atomic placement and TTR2 replay. `SessionRuntime` owns mutable game state and produces a coherent snapshot per transition.
- `tetris-adapter-protocol` defines wire types and parsing. `tetris-adapter` owns TCP, the broker, bounded mailboxes, replies and observation scheduling.
- `tetris-terminal` maps input to actions and renders immutable snapshots. Use crossterm for I/O, framebuffer diffs for text and Kitty graphics for pixel layers. Keep ratatui widgets out. See `docs/kitty-graphics.md`.
- Root `tui-tetris` composes the CLI and runners. Interactive and live headless modes share `src/runtime.rs`. Apply remote commands before local actions, tick once at 16 ms, then deliver results. Offline batches and replay use the session directly.

## Changes

- Use strict TDD for features, fixes and refactors. Confirm the intended test failure first. Implement rule changes in Core before adapting callers.
- Update `protocol/rules/` for portable rules or `docs/rules-spec.md` for local timing and input. Reflect either change in `docs/feature-matrix.md`.
- Follow `docs/adapter.md` for the AI protocol, schema, TCP profile and local policy. Preserve JSON messages, error codes and `TETRIS_AI_HOST`, `TETRIS_AI_PORT`, `TETRIS_AI_DISABLED`.
- Keep tick, rendering, observation building and serialization, and diff encoding allocation-free after warm-up.

## Validation

Run before each commit. See `docs/development-workflow.md` for additional Adapter lifecycle and hot-path checks.

```bash
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
git diff --check
```
