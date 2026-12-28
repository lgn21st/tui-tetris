# tui-tetris Adapter Implementation Profile

This profile documents tui-tetris behavior for the shared current protocol at
`protocol/adapter/SPEC.md`. It is not a portable implementation mandate.

## Protocol and transport

- Protocol version: `3.2.0`.
- Welcome reports `ruleset_id` from the runtime ruleset version
  (`guideline-ds-1.1.0`). The protocol version does not change when only the
  ruleset changes, so clients pinned to ruleset semantics must compare
  `ruleset_id`.
- TCP profile: `protocol/adapter/profiles/tcp-json-lines.md`.
- Default endpoint: `127.0.0.1:7777`.
- Maximum inbound payload: 65,536 bytes, excluding newline.
- Invalid UTF-8 and oversized frames close the connection.

## Controller policy

- The first handshaken `auto` or `controller` client becomes controller when
  none exists.
- A requested `observer` remains observer-locked for automatic promotion.
- Explicit release leaves the controller unassigned until claim.
- Controller disconnect promotes the eligible **handshaken** connected client
  with the lowest client id. Unhandshaken sockets stay observer-locked until
  hello and are not promotion candidates.
- Welcome reports `auto_promote_on_disconnect=true` and
  `promotion_order=lowest_client_id`.

## Command application

- The interactive and headless runners use the same `SessionRuntime` step.
- The fixed-step order is remote commands, local actions, game tick, then
  observation.
- Ack is emitted only after authoritative command application.
- Place commands execute directly against core state and roll back atomically on
  every error; this implementation does not emit `snapshot_required`.

## Step identity and event limits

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
  recent pending observation.
- Broadcast observations cross the sync/async boundary through one latest-only
  slot; they do not consume reliable bridge capacity.
- Ack, error, and targeted initial snapshots are delivered through the
  originating client's mailbox responder rather than a global reply queue.
- reliable queue capacity: `32` messages per client.
- Reliable overflow closes only the slow client; correlated responses are not
  silently dropped.
- Adapter status is latest-only rather than an unbounded history.
- no global reliable reply bridge: ack/error/snapshot replies use the originating
  client's bounded mailbox; periodic observations use one latest-only slot.
- A required hello snapshot request awaits bounded inbound capacity instead of
  being silently dropped when the command queue is full.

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

The stable local entry point delegates to the current conformance client:

```bash
python3 scripts/adapter_verify.py all
```

Repository validation: `cargo test --workspace`.
