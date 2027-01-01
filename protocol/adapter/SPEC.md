# Tetris AI Adapter Protocol 3.6.4

This document is the normative, implementation-neutral contract between a
Tetris game adapter and an AI client. The key words MUST, MUST NOT, SHOULD,
SHOULD NOT, and MAY are normative.

The standalone message schema is `schema.json`. Transport behavior is defined
by a selected profile such as `profiles/tcp-json-lines.md`.

## 1. Versioning and compatibility

- Every hello and welcome contains `protocol_version` as semantic version text.
- Compare the major component against the ASCII text `3`. Core components
  are nonempty ASCII decimal digit strings without leading zeroes except
  for `0`. They have no machine integer limit. Transport frame limits still
  apply. For example, `3.6.18446744073709551616` is compatible. Whitespace,
  including a trailing newline, is invalid. These rules concern version
  strings only. JSON integer fields remain bounded as specified in §2.
- Implementations of this release report `3.6.4` in welcome messages.
- `protocol_version` identifies the wire and lifecycle contract only. It does
  not identify gameplay rules; `welcome.ruleset_id` does.
- Version 3.0.0 intentionally replaces the ambiguous v2 event and ack shapes.
- A server MUST reject an incompatible major version with `protocol_mismatch`.
- A server MUST reject malformed semantic versions.
- Patch releases preserve message shapes and error-code compatibility.
- A welcome reports the server release. General clients SHOULD accept
  compatible 3.x peers and check the capabilities they need. A conformance
  probe for a specific release can require an exact version. Unknown
  diagnostic values MUST NOT turn a rejection into success.

## 2. Common message envelope

Every message contains:

- `type`: message type string.
- `seq`: unsigned 64-bit sequence or correlation number.
- `ts`: unsigned 64-bit Unix timestamp in milliseconds.

Every integer field MUST use a JSON number token matching the entire
pattern `0|-?[1-9][0-9]*` and satisfy its declared range. For example,
`3` is valid, while `3.0`, `3e0`, `-0`, `true` and `"3"` are invalid.
Validate the original token before coercion or reserialization. Preserve
the full unsigned 64-bit range without floating-point conversion.
Draft 7 integer validation alone cannot distinguish these numeric spellings.
A malformed action guard with a valid envelope returns `invalid_command`.
A well-formed guard that fails at dispatch returns `precondition_failed`.

Senders MUST use unique member names within each JSON object, comparing
names after JSON escape decoding. Receivers MUST reject duplicate protocol
fields before using their values. Duplicate top-level `type` or `seq` makes
routing ambiguous. A repeated guard field with a valid envelope returns
`invalid_command` and consumes the sequence. A parser that silently keeps
the last duplicate cannot enforce this contract on its decoded tree alone.

Names and enum values are case-sensitive. An envelope is a JSON object
with an unambiguous top-level message type and sequence for routing.
Payload validation includes checking the required timestamp.

The message types are hello, welcome, command, control, observation, ack, and
error.

## 3. Handshake

The first valid client message MUST be hello.

Hello requires `type`, `seq`, `ts`, `client`, `protocol_version`, `formats`, and
`requested`.

- `hello.seq` MUST equal `1`.
- `formats` MUST contain `json`.
- `requested.command_mode` declares a preference; welcome capabilities remain
  authoritative.
- `requested.role` MAY be `auto`, `controller`, or `observer`.
- Commands or control messages received before a valid hello return
  `handshake_required`.

Example:

```json
{"type":"hello","seq":1,"ts":1738291200000,"client":{"name":"tetris-ai","version":"0.1.0"},"protocol_version":"3.0.0","formats":["json"],"requested":{"stream_observations":true,"command_mode":"place","role":"auto"}}
```

Welcome requires `type`, `seq`, `ts`, `protocol_version`, `ruleset_id`,
`game_id`, `capabilities`, `client_id`, `role`, and `controller_id`.

- Each successful connection has exactly one welcome, before the first
  observation or ack. Errors may precede a successful handshake.
- `welcome.seq` echoes `hello.seq`.
- `client_id` is stable for the connection and unique among concurrent clients.
- `role` reports the role assigned at handshake time.
- `controller_id` is the active controller id or null. It equals
  `client_id` if and only if the assigned role is controller.
- `ruleset_id` is the implementation-defined stable identifier of the
  authoritative ruleset and its version, for example `guideline-ds-1.1.0`. It
  MUST be a non-empty string. A ruleset change MAY leave `protocol_version`
  unchanged, so a client that pins expected gameplay behavior MUST compare
  `ruleset_id` and MUST NOT infer a compatible ruleset from a compatible
  `protocol_version`.
- For JSON transport, `capabilities.formats` MUST contain `json`.
  Formats, command modes and feature lists advertise string names. New
  names may describe additional options without changing existing semantics.
  Ignore unsupported options when selecting capabilities. Preserve distinct
  names when checking set equality. Unknown names cannot authorize use of
  an unknown mode or change the meaning of a known action or piece.
  A server targeting older closed-enum clients should advertise known names
  only. The current command modes are `action` and `place`.
- `capabilities.features` is the legacy union of `features_always` and
  `features_optional`. Compare as sets, independent of order.
- `command_modes` lists supported modes. An action-only peer is valid.
  Observers do not require either mode. A client MUST check support before
  sending a command. `control_policy.promotion_order` is a non-empty
  implementation-defined string. Clients MAY treat it as opaque.

Optional booleans in `welcome.capabilities` advertise `action_precondition`,
`action_y_range` and `include_before`. Absence means unsupported.
`action_y_range=true` requires `action_precondition=true`. These
are command options, separate from the observation feature lists. Clients
MUST check the corresponding capability before use and MUST NOT silently
downgrade a guarded request to an unguarded one.

Example:

```json
{"type":"welcome","seq":1,"ts":1738291200100,"protocol_version":"3.6.4","ruleset_id":"guideline-ds-1.1.0","client_id":1,"role":"controller","controller_id":1,"game_id":"example-game","capabilities":{"action_precondition":true,"action_y_range":true,"include_before":true,"formats":["json"],"command_modes":["action","place"],"features":["hold","next","next_queue","can_hold","ghost_y","board_id","events","logical_step","state_hash","score","timers","combo","back_to_back"],"features_always":["next","next_queue","can_hold","board_id","events","logical_step","state_hash","score","timers","combo","back_to_back"],"features_optional":["hold","ghost_y"],"control_policy":{"auto_promote_on_disconnect":true,"promotion_order":"lowest_client_id"}}}
```

## 4. Sequencing and correlation

- After welcome, every command and control `seq` MUST be strictly greater than
  the previous client sequence on that connection.
- After welcome, a routable non-hello envelope with a larger sequence
  consumes it before payload validation, authorization and admission.
  This includes unknown string message types, rejected as `invalid_command`.
  Malformed envelopes without an unambiguous type and sequence do not
  advance the counter. Repeated hello is invalid and does not advance it.
  Retry rejected commands with a new sequence. Nested keys never identify
  the request.
- Duplicate or decreasing sequences return `invalid_command` and MUST NOT be
  enqueued or applied.
- Ack and error `seq` echo the triggering client sequence when available.
- Every ack includes `correlation_seq` equal to its `seq`. Both echo the
  request sequence. A game-command ack also includes
  `applied_step` and the `state_hash` of the authoritative result. Control ack
  messages omit those two game-state fields. Correlation identifies the request,
  not a distinct intermediate state. Match results to observations by step
  and hash, never by arrival order. An exact-step observation may be skipped.
- At send time, any observation step or successful game ack step already
  received on this connection is complete. Both `applied_step` and
  `decision_step` for the new command MUST exceed that bound. A decision
  alone does not certify completion. Freeze the bound per request. Later
  observations may overtake the reply and several outstanding commands may
  share a step. Do not impose strictly increasing steps across all replies.
- An unparseable frame MAY produce `error.seq = 0`.
- Observation sequences form an independent monotonically increasing stream.
- Clients MUST NOT compare observation sequences with ack/error sequences.
- Observation sequence gaps are valid. Targeted and broadcast observations
  share a single sequence order per connection, even when delivery coalesces.
- A command rejected with `backpressure` was not enqueued or applied. A retry
  uses a new, larger sequence.

## 5. Roles and control

- There is at most one controller.
- Only the controller may send command messages.
- Observer commands return `not_controller`.
- A client requesting role `observer` MUST NOT become controller as a side
  effect of hello or automatic disconnect promotion.
- `control(action="claim")` is idempotent for the active controller.
- Claim assigns an unowned controller role or returns `controller_active` when a
  different controller exists.
- Only the controller may release; other clients receive `not_controller`.
- Successful release returns ack and clears the assignment. This confirms
  a role change only. It does not certify completion of earlier game commands.
- Authorization applies at admission. Clients cannot assume an admitted
  command was cancelled by a later disconnect or controller change. After
  reconnecting, use a fresh observation before deciding whether to act again.
- Disconnect cleanup MUST remove stale controller assignments.
- An implementation MAY promote an eligible client after controller disconnect,
  but its stable policy MUST be exposed in
  `welcome.capabilities.control_policy`.
- This release has no asynchronous role-change message. Clients discover their
  effective authorization through later ack/error responses.

## 6. Commands

Exactly one command variant must match the schema. Do not send parameters
from another mode, unknown top-level command fields or null placeholders.

### 6.1 Action mode

```json
{"type":"command","seq":7,"ts":1730000001300,"mode":"action","actions":["rotateCw","moveLeft","hardDrop"]}
```

- `actions` MAY be empty and contains at most 32 actions.
- Standard actions are moveLeft, moveRight, softDrop, hardDrop, rotateCw,
  rotateCcw, hold, pause, and restart.
- If restart parameters are present, actions MUST contain `restart`.
- `restart.seed` is an unsigned 32-bit integer. It applies to the first
  restart in this group only. Each subsequent restart follows the ordinary
  unseeded restart policy. Every restart starts a new episode. For a clean
  seeded baseline, send restart alone and wait for a matching observation.

A successful action ack confirms that the server processed the group in
order. Individual inputs can be blocked or ignored, for example at a wall,
during pause, or when hold is unavailable. There is no rollback of earlier
actions and no guarantee of a particular resulting pose.

#### Optional action guard and pre-action pose

```json
{"type":"command","seq":9,"ts":1730000001400,"mode":"action","actions":["moveLeft","hardDrop"],"precondition":{"episode_id":3,"active_id":18,"x":4,"rotation":"north","y_range":{"min":12,"max":14}},"include_before":true}
```

- `precondition` requires unsigned 32-bit `episode_id` and `active_id`.
  Optional `x`, `y` (signed 8-bit origin coordinates) and `rotation` match
  the corresponding active fields exactly. Omitted pose fields are unconstrained.
  A gravity step can invalidate a height check while leaving identity intact.
- Only when `action_y_range` is advertised, clients MAY replace exact `y`
  with `y_range`. Supply exactly two signed 8-bit integer members, `min`
  and `max`. Match the live origin when `min <= y <= max`. Equal endpoints
  are equivalent to exact `y`. Supplying both forms, reversed bounds,
  nulls or missing endpoints MUST return `invalid_command` before dispatch.
  Draft 7 cannot compare siblings. Check endpoint order separately.
- Clients choose a continuous interval safe for the entire action group.
  The server checks only membership at dispatch. It makes no guarantee
  that all rows in the interval produce equivalent moves or locks.
  Without range support, use an independently safe exact row or stop.
  Never silently remove the height constraint.
- The authority MUST compare all supplied fields against live state immediately
  before the first action, including effects of earlier commands in this step.
  No input or tick may intervene between comparison and group execution.
  An absent active piece or any mismatch MUST return `precondition_failed`
  with the request sequence and execute zero actions. Other commands and
  the regular tick still proceed. Refresh state before making a new decision.
- The guard applies once, including for empty lists. Hold, restart or lock
  inside an admitted group can change the target of later actions. A guard
  does not test playability, timers or board contents.
- `include_before` defaults to false and is independent of the guard.
  When true, the successful ack MUST include `before` sampled at that same
  boundary, with both IDs and an `active` object in observation format or
  explicit null if absent. Both IDs are unsigned 32-bit integers. A non-null
  piece requires `kind`, `rotation` and signed 8-bit origin coordinates `x`
  and `y`. The integer encoding rules in §2 apply at every nesting level.
  When the option is false, omit `before`. Errors and control or
  place acks never include it. Neither option is valid in place mode.
- Missing IDs, unknown guard members, explicit null options and invalid
  field types are malformed commands, distinct from a valid guard mismatch.

```json
{"type":"ack","seq":9,"ts":1730000001416,"status":"ok","correlation_seq":9,"applied_step":43,"state_hash":"e1bca4d1b673b8c2","before":{"episode_id":3,"active_id":18,"active":{"kind":"t","x":4,"y":13,"rotation":"north"}}}
{"type":"error","seq":10,"ts":1730000001432,"code":"precondition_failed","decision_step":44,"reason":"y_mismatch","message":"action precondition failed"}
```

#### Guard rejection reasons

Starting in 3.6, only `precondition_failed` errors carry a mandatory
`reason`. Return exactly the first applicable reason in the following order.

| Priority | Reason | Condition |
| --- | --- | --- |
| 1 | `identity_exhausted` | Counter wrap prevents safe identification |
| 2 | `episode_mismatch` | Different episode |
| 3 | `no_active` | No active piece |
| 4 | `active_id_mismatch` | Different active instance |
| 5 | `x_mismatch` | Horizontal origin differs |
| 6 | `rotation_mismatch` | Rotation differs |
| 7 | `y_mismatch` | Height differs from exact y or lies outside the interval |

A missing reason on a legacy server gives no detail about the mismatch.
Clients SHOULD handle unknown future reasons as generic guard failures.
Do not parse `message` or infer that other fields matched.

#### Refresh after rejection

Starting in 3.5, each `precondition_failed` error MUST carry the unsigned
64-bit `decision_step` of the logical transition that evaluated the guard.
Only this error carries that field. Errors MUST omit `applied_step`,
`state_hash` and `before`. A rejection has no successful application step.
Commands admitted earlier or later in this step, local inputs and the tick
can all affect the completed snapshot.

For a new decision use the latest full observation from this live session
with `logical_step >= decision_step`, including a qualifying snapshot already
received. Ignore older buffered frames. An exact-step observation and an
extra targeted response are not required. At a new episode discard the
previous plan. Re-evaluate the active instance, pose and playability even
when the episode is unchanged. Never automatically retry the rejected group.

A client needing this recovery path SHOULD subscribe at hello. A non-streaming
connection receives no automatic refresh. On timeout or EOF stop waiting,
discard stale decisions and obtain a fresh streaming baseline before resuming.
Do not compare steps across sessions. With a pre-3.5 server a missing field
provides no freshness bound. Obtain a new streaming handshake after rejection
if a verified fresh baseline is required.

### 6.2 Place mode

```json
{"type":"command","seq":8,"ts":1730000001300,"mode":"place","place":{"x":3,"rotation":"east","useHold":false}}
```

- Within `place`, the names `precondition`, `include_before`, `actions`,
  `restart` and `use_hold` are reserved. Their presence, even with a null
  or false value, MUST reject an otherwise valid request with
  `invalid_command` before dispatch. Use `useHold`. Other extensions do
  not change placement semantics. Place does not support guards.
- `place.x` is the tetromino origin, not necessarily the leftmost occupied cell.
- Apply the requested hold first. A successful placement reaches the
  requested origin x and rotation, then hard drops and locks that piece.
  Check the result at dispatch, before later commands and the tick.
- Invalid or unreachable placements return `invalid_place`. Reachability
  is relative to the implementation's documented movement policy. An
  implementation need not search every legal path. For example, a target
  requiring a shift before rotation can fail under a rotate-first policy.
- Unavailable requested hold returns `hold_unavailable`.
- Place application MUST be atomic. Failure leaves board, active piece,
  hold/queue state, timers, score, and lifecycle state unchanged.

### 6.3 Application ordering

The authoritative game-side order is:

1. drain and apply accepted commands;
2. advance game rules;
3. emit observations.

An adapter sends ack only after the authoritative game loop applies the command.
Successful enqueue alone is insufficient. All successful game commands in
one logical step MUST report the same applied step and final state hash,
including the effects of later commands, local input and the tick in that step.

Successful game-command ack example:

```json
{"type":"ack","seq":8,"ts":1730000001316,"status":"ok","correlation_seq":8,"applied_step":42,"state_hash":"e1bca4d1b673b8c2"}
```

## 7. Observations

Every observation is a full snapshot, not a delta.

Required fields:

- `type`, `seq`, `ts`, `logical_step`;
- `playable`, `paused`, `game_over`;
- `episode_id`, `seed`, `piece_id`, `step_in_piece`;
- `board`, `board_id`;
- `next`, `next_queue`, `can_hold`;
- `events`, `state_hash`;
- `score`, `level`, `lines`;
- `combo`, `back_to_back`;
- `timers`.

Data invariants:

- `logical_step` counts completed transitions in this live session,
  including across restart. It never decreases. Several snapshots may
  describe the same step. For a given step all reported hashes MUST
  agree, even if a later step was observed before an ack arrived.
- A restart changes `episode_id`. Within an episode `piece_id` tracks
  successful spawns. A hard drop that locks and spawns a successor
  changes it. Do not require consecutive values or infer hold identity
  from it. `step_in_piece` counts simulation ticks for the current active
  instance, resetting on replacement before subsequent ticks. The first
  snapshot of an instance need not show zero. Neither counter is a guard.
- Board width is 10 and height is 20.
- Cell value 0 is empty; values 1 through 7 map to I, O, T, S, Z, J, L.
- `next_queue` contains exactly five pieces.
- `next == next_queue[0]`.
- `combo` is the current combo index; `-1` means no active chain.
- `back_to_back` is the current back-to-back flag.
- `active` is present when `playable` is true and MAY be absent otherwise.
- Servers advertising action guards or pre-action poses MUST include
  `active_id` in every observation. Within one episode this token changes
  on spawn or replacement, including a hold swap of identical kinds. Movement
  and rotation preserve it. When no active piece exists the token cannot
  authorize an action. Pair it with `episode_id`, never infer it from
  `piece_id`. An equal `state_hash` cannot substitute for the identity pair.
- Within an episode a server MUST NOT reuse an active ID before wrap.
  A sequence A → B → A for three distinct instances is invalid even if their
  poses coincide. IDs need not be consecutive. Restart must change episode.
- On counter exhaustion the server MUST prevent any reused pair from
  authorizing a cached guard, even if observations skip the wrap. It may
  end the session or reject guarded commands with `precondition_failed`
  until an unambiguous identity scope is established. Clients MUST invalidate
  cached decisions on restart, reconnect or detected wrap. Reconnecting
  alone does not reset a continuing game's counters.
- `ghost_y` and `hold` are optional.
- `events` contains zero to four events emitted by the represented logical
  transition, in causal order. It is never null. Retention beyond four events
  is implementation-defined. At capacity the list cannot establish the total
  number of locks. Repeated snapshots of a step do not imply new events.
- Omission and null are independent. Accept omitted or null `hold` and
  `ghost_y`, and omitted or null `active` only when not playable.
  `active_id` may be omitted only without either identity capability.
  When present it MUST be an unsigned 32-bit integer, never null.
- `board_id` changes only when locked board cells change.
- `state_hash` is an opaque 16-character lowercase hexadecimal digest.
  Check the decoded JSON string. Escapes are allowed and whitespace
  is not part of the digest.
- Hash equality is meaningful only within the same implementation and ruleset
  version.

Example:

```json
{"type":"observation","seq":42,"ts":1730000001200,"logical_step":42,"playable":true,"paused":false,"game_over":false,"episode_id":0,"seed":1,"piece_id":12,"active_id":14,"step_in_piece":0,"board":{"width":10,"height":20,"cells":[[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0]]},"board_id":123,"active":{"kind":"t","rotation":"north","x":4,"y":0},"ghost_y":17,"next":"i","next_queue":["i","o","t","s","z"],"can_hold":true,"events":[],"state_hash":"e1bca4d1b673b8c2","score":1200,"level":2,"lines":17,"combo":-1,"back_to_back":false,"timers":{"drop_ms":320,"lock_ms":120,"line_clear_ms":0}}
```

## 8. Lifecycle and determinism

- `playable` describes game lifecycle, not client authorization.
- `playable=true` means the game is neither paused nor game-over and can advance
  for an authorized controller.
- Observers MAY receive playable snapshots without command authority.
- Pause behavior and ignored gameplay actions MUST be deterministic.
- Restart returns ack or a typed error.
- Restart initializes a playable episode. Later actions, other commands,
  local input and the tick determine the final observable state. For example,
  `["restart", "pause"]` can yield a successful ack and a paused snapshot.
  No intermediate playable snapshot is required. Healthy streaming peers
  MUST receive the new episode or a newer one within a bounded
  implementation-defined interval (two seconds recommended). Expect a
  playable snapshot only while the episode remains playable.
- A supplied restart seed derives the implementation's complete gameplay RNG
  stream.
- Equal implementation, ruleset, seed, initial state, and command sequence MUST
  produce identical gameplay trajectories given identical application steps,
  within-step ordering, intervening ticks and local inputs. Wire order alone
  does not determine the simulation schedule.
- Cross-implementation state hashes and piece sequences need not match.
- Scores, replays, and state hashes are comparable only within one
  implementation and one `ruleset_id`.

## 9. Delivery and backpressure

- Streaming hello requests an immediate full snapshot.
- Implementations SHOULD emit immediate snapshots for piece spawn/lock, pause
  changes, and game-over changes.
- Observation delivery is latest-state oriented and MAY skip superseded full
  snapshots. A pending initial or other targeted snapshot MAY be replaced
  only by a full snapshot on the same connection with a strictly greater
  observation sequence for the same episode or a subsequent episode after
  restart. An older broadcast MUST NOT displace a newer targeted snapshot.
- Welcome, ack, error, and targeted non-observation responses MUST NOT be
  silently dropped.
- Resource exhaustion MUST remain isolated from unrelated clients and the
  authoritative game loop.
- A full inbound command queue returns `backpressure` without applying the
  command and SHOULD include `retry_after_ms`. When present on any error
  this field MUST be a positive unsigned 64-bit integer.

### 9.1 Orderly shutdown

When intentionally ending a live session, the adapter MUST stop admission,
preserve the last completed state and drain already generated replies in
connection order. Each healthy streaming connection MUST receive a local
transport flush of the final full snapshot after pending replies. This
snapshot may repeat a step with a higher sequence. Non-streaming connections
drain replies only. Implementations MUST bound the whole drain, isolate slow
peers, and report failed or timed-out connections locally. Queue acceptance
alone is insufficient. Local flush cannot establish remote processing.

A budget can expire with `game_over=false`. Disconnect alone proves neither
top-out nor rejection. A command without a definitive reply has unknown
outcome. Clients MUST NOT implicitly replay it on reconnect.

## 10. Errors

Required error codes:

- `handshake_required`
- `protocol_mismatch`
- `not_controller`
- `controller_active`
- `invalid_command`
- `invalid_place`
- `hold_unavailable`
- `precondition_failed`
- `snapshot_required` (reserved for compatibility, no mandatory trigger)
- `backpressure`

## 11. Conformance

Conformance requires evidence for:

- handshake, version, framing, and sequencing;
- deterministic controller/observer lifecycle;
- command authorization and post-application acknowledgement;
- atomic place failures;
- when supported, stale guards across gravity, hold, lock and restart,
  same-step pose changes, blocked actions and requested pre-action poses;
- complete schema-valid observations;
- deterministic seeded restart;
- bounded backpressure and slow-client isolation;
- reconnect and closed-loop stability;
- orderly shutdown with pending replies and a slow peer.

Reject pre-welcome observations, duplicate welcomes, contradictory role
assignments and misplaced place parameters. Test hash equality with both
delivery orders and a newer snapshot intervening. When `before` was requested,
its identity and pose must satisfy every supplied guard condition on success.

Test action-only welcome, alternative promotion policies, duplicate members,
noncanonical integer constants, matching ACK sequences, restart followed by
pause, and two restarts sharing one seed parameter. Check the advertised
placement policy and atomic rollback after hold and partial movement.

Validate individual frames against the schema and test temporal behavior
separately. Example traces for conformance tests:

1. After welcome, hold initial snapshot seq 10 for episode A. Publish a full
   broadcast seq 11 for A before the writer runs. Delivering only 11 is valid.
   A late 10 must never follow 11. A restart into B can supersede A with 12.
2. On an empty board with five successful hard drops in a single step,
   verify five locks from the simulation even though at most four events are
   visible. The ack and any snapshot of that step share its final hash.
3. At step 64 accept a hard drop, then reject a second group targeting the
   replaced instance. The ack has applied step 64 and the error has decision
   step 64. Discard an observation of step 63. If 64 was coalesced, a full
   snapshot of step 67 qualifies for replanning.
4. Let gravity change only y. A stale height guard fails while the same
   identity-only guard may pass. Swap held and active pieces of the same
   kind and verify that the old identity fails even at the same pose.
5. With range support, accept both endpoints of [2, 5]. Reject 1 and 6
   with `y_mismatch`. When x also differs, report `x_mismatch` and retain
   the same decision step. A malformed interval has neither diagnostic field.

The bundled black-box client covers the portable happy paths. Implementations
must add local tests for error paths, resource bounds, and process cleanup.
