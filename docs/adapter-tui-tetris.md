# tui-tetris Adapter Implementation Profile

This profile documents tui-tetris behavior for the shared current protocol at
`protocol/adapter/SPEC.md`. It is not a portable implementation mandate.

## Protocol and transport

- Protocol version: `3.6.4`.
- Welcome reports the combined rules and timing profile in `ruleset_id`
  (`guideline-ds-1.1.0+tui-tetris-timing-1.1.0`). Compare it independently
  of the protocol version when evaluating deterministic runs.
- TCP profile: `protocol/adapter/profiles/tcp-json-lines.md`.
- Default endpoint: `127.0.0.1:7777`.
- Maximum inbound payload: 65,536 bytes, excluding newline.
- Invalid UTF-8 and oversized frames close the connection. EOF discards
  the incomplete frame. Malformed JSON yields sequence 0.
- Up to 128 concurrent connections are admitted per instance, including
  handshakes and closing connections. Excess sockets close immediately.
- Hello must complete within 5 seconds. After hello, an idle connection may
  stay open. A partial frame has 5 seconds from the first buffered byte.
  Each write or flush and admission of the initial snapshot request also
  have a 5-second limit. Expiry closes the affected connection.
- Reader and writer share one cleanup path. Reader exit allows the writer
  up to 100 ms to drain. Writer exit wakes an idle reader.

## Controller policy

- The first handshaken `auto` or `controller` client becomes controller when
  none exists.
- A requested `observer` remains observer-locked for automatic promotion.
- Release clears the assignment without promotion. A later claim or eligible
  hello can take the vacant role. Commands already queued retain their order
  after release, disconnect or promotion. Release ack is not a step barrier.
- Controller disconnect promotes the eligible **handshaken** connected client
  with the lowest client id. Unhandshaken sockets stay observer-locked until
  hello and are not promotion candidates.
- Welcome reports `auto_promote_on_disconnect=true` and
  `promotion_order=lowest_client_id`.

## Guarded actions

The server advertises `action_precondition`, `action_y_range` and `include_before`. Use the latest observation's
`episode_id` and `active_id` for instance protection. A nonempty hold swap
can preserve `piece_id` while changing `active_id`. Add `y` only if natural
descent should invalidate the decision. A failed guard consumes the sequence
and returns `precondition_failed` without applying any action.
For consecutive acceptable rows use `y_range` with inclusive `min` and `max`
instead of `y`. The client owns equivalence analysis. Session checks one
interval against the live origin. The first failed check supplies `reason`
in SPEC §6.1 order. Both exact and interval failures use `y_mismatch`.
The optional `before.active` describes the piece at command dispatch, including
earlier commands in that step. A blocked move still receives a successful
ack. The adapter hash excludes the active token and pre-action pose.

Use `error.decision_step` as the minimum logical step for replanning after
`precondition_failed`. The existing observation cadence continues. No extra
snapshot is queued. A non-streaming client must establish a streaming baseline
to observe the state. Invalid integer encodings fail before dispatch.

The public IDs remain unsigned 32-bit counters. If `active_id` wraps, all
guarded actions fail for the rest of the episode. An unguarded restart can
establish a new episode. If `episode_id` wraps, a new session is required.
Reconnecting to the same live game cannot restore identity uniqueness.

## Restart and placement

A supplied seed applies to the first restart in its group. Further restarts
use the current piece queue RNG state. Only the completed step is observed,
so a later pause or top-out can supersede the playable restart state.

The decoder rejects reserved action fields and `use_hold` nested in place
before the command enters the queue. Other extension fields remain ignored.
Place works on a candidate game. After optional hold, try the shorter
rotation direction first (clockwise on ties), then the other direction
if rotation failed. From the first successful rotation, move horizontally
to the requested origin and hard drop. A blocked shift fails the placement.
There is no alternate path search after a successful rotation. Commit the
candidate only on success.

## Step identity and event limits

- Session steps continue across restart. Successful draws increment
  `piece_id`, including the draw on empty hold. A nonempty hold swap
  preserves that counter but changes `active_id`. The per-piece tick count
  resets for either replacement. It advances with an active piece during
  line-clear delay and stops when paused or game over.

- A failed `place` leaves game state unchanged. This implementation does not emit `snapshot_required`.
- The live executor drains up to 32 inbound messages per step. Snapshot
  requests read the previous completed step. Commands execute in queue order,
  then local input and one tick. Successful acks use the final step hash.
- The first 4 events in a step after its last restart are retained in causal
  order. Later locks still apply. Use the board and counters for final state.
- Repeated snapshots of one step include the same events and hash. A step
  without locks clears the list. The adapter hash excludes the logical step
  and command outcomes. Replay includes both.

## Observation scheduling and delivery

- The observe client accepts up to 65,536 payload bytes plus LF. It coalesces
  pending frames and closes the reader on timeout during handshake or on exit.
- Default frequency: 20 Hz, configurable from 1 through 60 Hz.
- Scheduling uses a fixed-step phase accumulator so non-divisor frequencies do
  not accumulate integer-period drift.
- Piece, lock, pause, and game-over transitions request immediate snapshots.
- No periodic observation is built when no streaming subscriber exists.
- Full observations are shared for fanout and each client retains only the most
  recent pending observation. The mailbox retains its highest accepted sequence
  even after a read. Delayed older broadcasts cannot replace newer direct snapshots.
  The observe client validates the observer welcome, compatible version, ruleset
  identifier and capability union. It ignores duplicate or stale observation sequences.
- Broadcast observations cross the sync/async boundary through one latest-only
  slot; they do not consume reliable bridge capacity.
- Ack, error, and targeted initial snapshots are delivered through the
  originating client's mailbox responder rather than a global reply queue.
- reliable queue capacity: `32` messages per client.
- Reliable overflow closes only the slow client; correlated responses are not
  silently dropped.
- Adapter status is latest-only rather than an unbounded history.
- A required hello snapshot request awaits bounded inbound capacity instead of
  being silently dropped when the command queue is full.

## Orderly shutdown

Live headless top-out, budget exhaustion and interactive quit call
`Adapter::shutdown`. One notification stops the listener and readers. Each
writer drains its reliable FIFO, then flushes a fresh full snapshot of the
last completed step for streaming clients, independent of cadence. This can
repeat the last step with a higher sequence. There is no extra tick.
All connections share one second for queue admission and local flush.
A failure or timeout identifies the affected client on stderr and results in
a nonzero exit. The headless report remains available on stdout. A normal
budget exit can leave the game playable. Process kills and crashes cannot
guarantee a drain.

## Runtime configuration

| Variable | Default | Meaning |
| --- | --- | --- |
| `TETRIS_AI_HOST` | `127.0.0.1` | Bind host |
| `TETRIS_AI_PORT` | `7777` | Bind port; `0` selects an ephemeral test port |
| `TETRIS_AI_DISABLED` | unset | `1` or `true` disables the adapter |
| `TETRIS_AI_MAX_PENDING` | `10` | Inbound command capacity |
| `TETRIS_AI_OBS_HZ` | `20` | Observation frequency, clamped to 1..60 |
| `TETRIS_AI_LOG_PATH` | unset | Optional newline-delimited wire log |
| `TETRIS_AI_LOG_EVERY_N` | `1` | Log sampling interval |
| `TETRIS_AI_LOG_MAX_LINES` | unlimited | Optional persisted-line limit |

## Logging and startup

- wire-log queue capacity: `1,024` best-effort records.
- Log storage latency and failure never participate in protocol ordering.
- Dropped diagnostic log records are allowed; the wire log is not an audit log.
- The async server performs the single authoritative bind and reports the actual
  address or bind error to the synchronous caller.
- Client registry and controller id share one broker lock and one controller
  source of truth. Socket or disk I/O is not awaited while it is held.
- Writer shutdown is bounded so dead peers do not retain tasks indefinitely.

## Local verification

The local entry point runs the conformance client with jsonschema 4.18–4.x.
If unavailable in Python, it delegates to uv using the script metadata.
The first uv run may need network access to cache the dependencies.

```bash
python3 scripts/adapter_verify.py all
```

Repository validation: `cargo test --workspace`.
