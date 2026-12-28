## Implementation map

- Wire types and parsing: `crates/tetris-adapter-protocol/src/protocol.rs`
- TCP connection/control flow: `crates/tetris-adapter/src/adapter/server.rs`
- Startup and sync/async bridge: `crates/tetris-adapter/src/adapter/runtime.rs`, `crates/tetris-adapter/src/adapter/server_config.rs`
- Per-client delivery/backpressure: `crates/tetris-adapter/src/adapter/client_mailbox.rs`
- Diagnostic persistence: `crates/tetris-adapter/src/adapter/wire_log.rs`
- Live orchestration in `src/runtime.rs` and command execution in `crates/tetris-session/src/engine/session.rs`
- Correlated replies in `crates/tetris-adapter/src/adapter/replies.rs` and place error mapping in `crates/tetris-adapter/src/adapter/command_apply.rs`
- Server framing in `crates/tetris-adapter/src/adapter/framing.rs` and observer lifecycle in `src/observe.rs`
- Snapshots and cadence: `crates/tetris-adapter/src/adapter/observation.rs`, `crates/tetris-adapter/src/adapter/observation_schedule.rs`

Treat the current `SPEC.md`, schema, and selected transport profile as the portable compatibility contract. Treat `docs/adapter-tui-tetris.md` as this repository's implementation profile. Never require another project to copy local queue capacities, runtime primitives, logging internals, or scheduling algorithms.

## Choose the TDD Boundary

- Protocol parsing, validation, or error mapping: unit tests in `protocol.rs` or `server_tests.rs`.
- Role, sequencing, command, and documented acceptance behavior: `tests/adapter_acceptance_test.rs`.
- TCP framing, flush/ack ordering, bind errors, disconnects, and status: `tests/adapter_e2e_test.rs`.
- Test batches and broadcast cadence in `tests/adapter_e2e_test.rs`. The clock in `tests/support/mod.rs` uses the shared `advance` executor with streaming disabled and explicitly requests samples.
- Reconnect, restart seeds, deterministic trajectories, or hangs: `tests/adapter_closed_loop_test.rs`.
- Documentation examples/schema/constants: `tests/adapter_docs_test.rs`.
- Mailbox or logger queue policy: colocated unit tests in `client_mailbox.rs` or `wire_log.rs`.
- Slow-client isolation: pair mailbox unit coverage with a TCP-level test proving a stalled client is closed within a bound while another client remains responsive. Prefer a deterministic capacity or test hook over a large, timing-sensitive socket flood.

Add the failing test before implementation and confirm the failure represents the intended contract.

## Verify Protocol Semantics

1. Require `hello` before command/control and enforce compatible semver plus `seq=1`.
2. Enforce strictly increasing client sequences; echo triggering sequences in welcome/ack/error.
3. Keep at most one controller; preserve observer locks, claim/release rules, and lowest-id eligible promotion on controller disconnect.
4. Acknowledge gameplay commands only after the fixed-step game loop applies them.
5. Reject a full inbound command queue with `backpressure` without enqueueing or applying the command.
6. Keep place application atomic on every error path.
7. Preserve deterministic restart seed, episode, queue, and state-hash behavior.

## Verify Concurrency and Resource Bounds

- Accept at most 65,536 payload bytes per inbound JSON line and reject invalid UTF-8 without unbounded buffering.
- Keep the inbound command channel bounded.
- Keep reliable per-client output bounded; never silently drop welcome/ack/error. On reliable overflow, isolate and close only the slow client.
- Keep at most one pending observation per client; newer full snapshots may replace older pending snapshots, so sequence gaps are valid.
- Keep adapter status latest-only rather than accumulating connection history.
- Keep wire logging bounded and best-effort; disk latency or logger failure must not block sockets, protocol ordering, or game state.
- Keep client removal and controller promotion atomic under the single `BrokerState` write lock. Release the guard before awaiting socket or disk I/O.
- Check observer frame coalescing, the 65,536-byte payload limit plus LF, socket shutdown and reader cleanup on drop.
- Bound writer shutdown so dead peers cannot retain tasks indefinitely.
- Use one authoritative async bind and propagate its success/error; do not probe and release the address before server startup.

## Verify Observation Semantics

- Emit full snapshots with every required field and the documented board encoding.
- Keep `board_id`, `state_hash`, timers, `events[]`, hold, and queue semantics aligned with core snapshots.
- Snapshot requests read the last completed step. Repeated reads preserve its events and hash. Retain the first four locks after the last restart within the step. Clear events on a step without locks.
- Compare successful batch acks with the observation for that step. The adapter hash includes retained events. TTR2 additionally hashes the logical step and ordered command outcomes.
- Preserve fixed-step phase-accumulator cadence and immediate critical-transition snapshots.
- Do not build periodic observations when no streaming subscriber exists.
- Preserve `Arc` fanout and the observation no-allocation gate.

## Synchronize Documentation

Update `protocol/adapter/` only for portable fields, errors, lifecycle semantics, or transport guarantees. Maintain one current protocol package: update its files in place, bump `VERSION` according to semantic versioning, and append upgrade guidance to `CHANGELOG.md`; never create per-version directories. After an upgrade, prepare a concise notification prompt for dependent project agents. Update `docs/adapter-tui-tetris.md` for queue policy, runtime configuration, scheduling, logging, startup, or other local choices. Keep `docs/adapter.md` as the navigation boundary between them. Update `docs/architecture.md`, `docs/feature-matrix.md`, and the project `CHANGELOG.md` when their claims are affected. Add or adjust `adapter_docs_test.rs` assertions for package completeness and boundary leaks.
