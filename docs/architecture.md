# Architecture

This document describes the current dependency boundaries and runtime flows.
Portable rules: `protocol/rules/SPEC.md`. Local timing: `rules-spec.md`.
Wire: `adapter.md`. `SessionRuntime` stays synchronous and single-owner;
TCP uses one Tokio runtime.

## Dependency Boundaries

```text
app (`tui-tetris`)
  |-- runtime -------------------> tetris-session
  |-- tetris-adapter ---------> tetris-session -> tetris-core
  |                  `--------> tetris-adapter-protocol -> tetris-core
  |-- tetris-terminal --------> tetris-core
  `-- observe/replay CLI -----> immutable protocol/session APIs
```

- `core` owns deterministic game state, rules, scoring, timing, RNG, and raw
  snapshot projection. It has no terminal, network, serde, or async dependency.
- `engine::session` is the authoritative application transition boundary. It
  owns `GameState` and `SnapshotStore`, applies remote commands before local
  actions, ticks core once, returns `Transition`, and refreshes one coherent
  snapshot.
- `engine::fixed_step` owns pure elapsed-time/backlog accounting. It retains
  fractional and excess backlog while limiting one outer-loop burst to eight
  steps.
- `input` translates terminal key state into queued `GameAction` values. It never
  mutates game state.
- `term` renders immutable `GameViewModel` values: typography (HUD, side panel,
  borders, banners) through a framebuffer and diff flush, and the playfield
  through the pixel layers. Play and observe inject the same five-line
  `HudOverlay`. It never mutates game rules.
- `term::kitty` owns the playfield: `WellRenderer` paints an opaque board layer
  (`z=0`) and a transparent motion layer (`z=1`), retransmits each only when its
  own content hash changes, and encodes the escapes (zlib, chunking, tmux
  passthrough). There is no cell-based board renderer.
- `graphics` (root crate) is composition only: it resolves the backend, measures
  the cell grid, and hands the escapes to `TerminalRenderer::write_raw` after the
  text pass. It refuses to start when the terminal cannot render pixels.
- `adapter` owns TCP framing/writer, the client broker, per-client mailboxes,
  observation scheduling, and the sync/async bridge; wire types live in the
  separate adapter-protocol crate. Line read/write lives in `framing`.
- `main` is only a composition root. Interactive and headless modes install
  different ports around `src/runtime.rs::step_session`. Its `advance` function
  collects input, calls the session and routes replies through Adapter.
  TCP fixtures use the same executor with a controlled clock. They may request
  a sample after idle steps. Live broadcast cadence is tested separately.
  Finite offline batches and replay use the session directly.
- Workspace crates import APIs from their owning crate directly. Member crates
  and the root application do not reexport dependency layers as compatibility
  facades.

Architecture boundary tests prevent platform imports in `core`, direct game
mutation from `main`, duplicate adapter outbound variants, and unbounded
production adapter channels. Cargo compiles core, session, protocol, adapter,
and terminal as independent source-owning workspace packages. Adapter TCP
tests share one bounded client/server fixture rather than duplicating socket,
framing, and timeout setup.

## Authoritative Fixed Step

Interactive and live headless modes share this 16 ms step:

1. Drain up to 32 inbound messages, including requests for the last completed snapshot.
2. Apply remote commands and record their outcomes.
3. Apply queued local press and DAS/ARR actions.
4. Tick `GameState` exactly once with `TICK_MS`.
5. Capture zero to four ordered core events into `Transition` and observation
   scheduling. Keep the first four locks after the last restart within this step.
6. Refresh `SnapshotStore` (board on `(episode_id, board_id)` change, metadata always).
7. Deliver correlated replies and publish an observation when due.

Initial key presses are queued until this boundary; terminal event handling no
longer mutates `GameState` between ticks. `FixedStepClock` retains elapsed
backlog and returns at most eight steps per outer-loop iteration.

## Snapshot and Event Ownership

`SessionRuntime` is the only production owner of mutable game state.
`SnapshotStore` guarantees that consumers cannot combine current metadata with
an obsolete board. `Transition.changed` compares coherent before/after snapshots
and therefore includes timer and step-counter-only changes.

Core lock/line-clear events are captured once at the session boundary and
copied into `Transition`. Adapter cadence uses the coherent `GameSnapshot`
(including `active_id`) plus those events rather than reading `GameState`
getters, so additional replay or diagnostic consumers can use the same
transition. Each step replaces the previous event list, including when empty.
Repeated reads of the completed step preserve the list. Additional locks still
affect the board and score. A restart discards events of the previous episode.

## Adapter Concurrency and Backpressure

- `server` binds and admits connections. `server/connection` owns handshake,
  writer shutdown and the per-reader sequence. `server/broker` serializes
  control changes. The protocol crate owns inbound decoding, version checks
  and observation types. `command_apply` maps validated commands to session inputs.
- `BrokerState` contains the client registry and the single authoritative
  `controller_id` under one lock. There is no per-client controller flag.
- Disconnect removal and lowest-id eligible promotion are one broker write
  transaction.
- Accepted commands carry a responder for their originating per-client mailbox.
  Ack, error, and targeted snapshot delivery bypass the global dispatcher;
  reliable overflow closes only that slow client.
- A streaming hello awaits bounded command-queue capacity for its required
  initial snapshot request. It cannot silently lose that request.
- There is no global reliable reply channel; correlated replies go directly to
  the originating client's bounded mailbox.
- Broadcast observations use one latest-only watch slot and one typed
  `Arc<ObservationMessage>` representation.
- Each client has a 32-message reliable queue and one replaceable observation.
  Direct snapshots and broadcasts compare and replace under the same watch
  lock. Consuming the value preserves the sequence watermark.
- Normal live shutdown stops admission and signals all connections with the
  final snapshot. Each writer drains its FIFO before flushing that snapshot
  for streaming clients. The adapter joins connections under one deadline.
- Adapter status is latest-only; wire logging has a bounded 1,024-record
  best-effort queue.
- Socket and disk I/O are never awaited while broker state is locked.
- Writer shutdown and authoritative startup bind remain bounded.

The observe client keeps a single replaceable frame. Its three notification slots
cover one welcome, one pending frame and one end or error. Dropping the observer
shuts down the socket and joins its reader, including failed handshakes.

Core retains high bits for both identity counters and projects the low
32 bits into snapshots. Session rejects ambiguous guards before dispatch.
The adapter attaches the completed transition number to guard failures.
Observation scheduling and replay inputs do not depend on error delivery.

## State Hashing

Adapter `state_hash` uses canonical field-by-field FNV-1a encoding with explicit
integer byte order and enum codes. It does not depend on Rust's `Hash`
implementation or platform layout. The session caches board bytes and their hash by episode and board revision.

The adapter hashes the projected snapshot and retained events. All successful
commands in a batch share the final step identity. The logical step travels
separately. TTR2 also hashes the logical step and ordered command outcomes.
Neither digest covers private RNG state, derived ghost position or the active
change token. A matching digest alone cannot prove identical future play.

A legacy tape that recorded a stale board on a same-step restart and lock may
report a mismatch. Preserve the original and inspect the first divergent step.
TTR2 preserves existing A and P records and outcome codes. Guarded actions
use tab-separated `R G seed actions episode_id active_id x y rotation`
records. A dash denotes an omitted seed or pose component.
The y column stores a decimal row for exact and single-row guards, or
`min..max` for a wider inclusive interval. Pre-3.6 readers cannot parse
intervals. Readers before 3.4 reject all G records. Reasons are derived
on replay and do not change guard failure outcome code 7. The session
re-evaluates guards against the live piece before each command and captures
its pre-action pose. The adapter alone tracks the response preference, so
`include_before` has no effect on tape contents or hashes.

## Performance Contracts

- Core tick, unified session/input/observation/render no-I/O flow, adapter
  observation build/serialization, terminal `GameView` rendering, and
  `encode_diff_into` have allocation gates.
- Active frames bypass change detection in the throttle. Paused and game-over
  frames compare the full snapshot, HUD inputs and viewport and refresh at least
  every 250 ms when the loop is running.
- Framebuffer output remains diff-based and skips unchanged writes/flushes.
- Well layers are retransmitted only on a content-hash change, re-deflate into
  reused buffers, and are skipped entirely when their pixels are unchanged
  (`kitty_well_skip`). The board layer (~3 KB, 184 µs) is only resent on a lock
  or a clear; the motion layer (~0.4 KB, 42 µs) on each piece movement.
- Observation construction is skipped when no streaming subscriber exists.
- Criterion covers active tick, snapshot paths, observation serialization,
  command parsing, diff encoding, render pipelines, and injected writer dispatch.

See [development workflow](development-workflow.md) for verification commands.
