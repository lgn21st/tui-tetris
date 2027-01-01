# Changelog

## [Unreleased]

- Adapter Protocol 3.6.4 checks causal reply ordering, observation consistency,
  controller assignment and error fields. JSON welcomes require JSON support.
  Rust capability enums retain extension strings and no longer implement Copy.

- Adapter Protocol 3.6.3 aligns Rust and Python reception, checks command
  outcomes against observed steps, and rejects misplaced place parameters.
  The live conformance client uses the same jsonschema dependency as the
  offline checker.

- Adapter Protocol 3.6.2 validates nested ACK and observation poses in the
  online checker and accepts valid 3.x version text beyond u64 limits.

- Adapter Protocol 3.6.1 accepts alternative server capabilities in observe,
  clarifies restart and placement, and aligns wire validation and TCP checks.

- Adapter Protocol 3.6.0 supports inclusive action height intervals and
  structured guard failures. TTR2 can replay interval guards.

- Adapter Protocol 3.5.0 reports guard decision steps, checks integer wire
  spelling and rejects ambiguous guarded actions after identity wrap.

- Adapter Protocol 3.4.0 adds atomic action guards, optional pre-action poses
  and active instance IDs. TTR2 preserves guarded commands in new G records.

- Upgrade Adapter Protocol to 3.3.0. Drain replies and final snapshots on
  live headless and interactive shutdown. Reject contradictory playable flags.

- Adapter Protocol 3.2.1 tightens command and frame validation, correlation,
  observation ordering and connection cleanup. See `protocol/adapter/CHANGELOG.md`
  and `docs/adapter-tui-tetris.md` for compatibility and local resource limits.

- Probe Kitty graphics on Unix at startup, including Rex. Removed terminal allowlists and the TUI_TETRIS_TMUX_CLIENT override.

- Removed the standalone `input-test` key logger and unused Rust helpers `GameState::hold_piece`, `Board::is_out_of_bounds` and `KittyEscapeWriter::delete_image`. Read `GameSnapshot::hold` and use `Board::get` for bounds checks.
- Refresh cached boards across episode changes even when the board revision repeats. Older TTR2 recordings affected by stale boards can now report a verification mismatch.
- Share live step execution with TCP fixtures. Preserve the completed step's events across reads and compute one identity for successful batch replies.
- Bound observer frames and pending notifications, close idle readers on disconnect and skip active-frame fingerprint calculation.
- Playfield and HUD previews are drawn with layered Kitty graphics instead of character cells (`docs/kitty-graphics.md`); the game refuses to start without a pixel backend
- Layers split by change frequency: opaque board (`z=0`, RGB) on a lock or clear, transparent motion (`z=1`, RGBA) per piece movement, plus native-size HOLD/NEXT sprites at half a board mino
- The frame hugs the pixel grid, so minos are exact squares (19 text rows for 20 minos on an 8x17 cell, image sent at device resolution); cells fill their band edge to edge and one painter covers falling and locked pieces
- Motion-layer effects: drop shadow, translucent ghost silhouette, lock-delay whitening, line-clear flash, pause dim; pieces move exactly one row per gravity tick, as in arcade Tetris
- The side panel keeps the cell renderer's composition, warns once on stderr when the terminal is too narrow for it, and the playfield gates now include the layer benchmarks
- Gravity follows the Guideline curve to a normal-mode ceiling of 7 ms/row (≈2.4G) from level 15, instead of plateauing at 120 ms; soft drop clamps to at least 1 ms
- Local timing profile `tui-tetris-timing-1.1.0` is recorded with the portable ruleset as `<ruleset>+<timing>` in replay metadata, `welcome.ruleset_id`, and `diagnostic`
- Bounded-budget evaluation: `headless --budget-lines` / `--budget-pieces` and `replay eval` report a run's score at a fixed budget instead of relying on unbounded survival
- Adapter protocol `3.2.0`: `welcome` reports `ruleset_id` so clients can detect a ruleset change that leaves `protocol_version` unchanged
- Play and observe share one five-line `HudOverlay`; the HUD next queue always shows five pieces and the adapter status floats at the top-left
- Portable ruleset `guideline-ds-1.1.0`: 0-line locks are B2B neutral, a Mini T-Spin from the final SRS 1×2 kick scores as Full, and a 0-line T-Spin does not break back-to-back
- SRS kicks negate wiki `dy` on this Y-down board; lock delay 500 ms / 15 Extended Placement resets
- Guideline DS/Friends scoring: 100/300/500/800, Mini-with-lines B2B, combo × guideline level
- Replay id `guideline-ds-1.1.0`; adapter protocol 3.1.0 adds observation `combo` / `back_to_back`
- `GameState::take_last_event` is test-only; production drains `take_events`
- Adapter TCP line read/write lives in `framing`
