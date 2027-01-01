# Adapter Protocol Changelog

## 3.6.4

- Check game replies against steps completed before sending. Check observation
  order and same-step hashes before replacing a pending observer frame.
- Verify assigned roles, error field combinations and positive retry delays.
  Separate live checkpoint comparisons from controlled determinism tests.
- JSON welcomes must advertise `json`. Empty or non-JSON-only format lists
  previously passed validation. Allow additional capability names and compare
  the full feature union. Older strict readers may reject unfamiliar names.
- Clarify observation omission and null rules. No new messages, error codes
  or gameplay changes. The reference server advertises the same capabilities.

## 3.6.3

- Share Draft 7 validation across the online and offline tools. Check
  handshake order, request correlation, guarded poses and same-step hashes.
  The online tool now requires jsonschema 4.18–4.x, available through uv.
- Accept equivalent JSON escapes in state hashes. Reject invalid nested
  representations and missing negotiated identity. Clarify counters and
  sequence consumption for unknown types.
- Compatibility note: misplaced action parameters and `use_hold` inside
  `place` now return `invalid_command` instead of being silently ignored.
  Unrelated extension names remain allowed. No new messages or error codes.

## 3.6.2

- Validate both IDs and the full active piece in online pre-action ACK
  checks. Apply the same piece checks to observations. Preserve explicit
  null when no active piece exists.
- Match 3.x version components as text without a machine integer limit.
  Reject whitespace, including a trailing newline. Use the same version
  vectors for hello, welcome and TCP handshake tests.
- No changes to message shapes, capabilities, error codes or gameplay.
  Existing numeric JSON fields retain their declared ranges.

## 3.6.1

- Clarify compatible mode sets, promotion policies, ACK correlation,
  seeded restart groups, final snapshots and placement reachability.
- Check integer constants, duplicate JSON fields and cross-field invariants.
  Add portable welcome vectors. Count actual drops in determinism checks.
- Keep wire fields, error codes and capability flags unchanged.

## 3.6.0

- Check `welcome.capabilities.action_y_range` before using the optional
  closed interval `precondition.y_range`. Existing exact `y` remains valid.
- Guard rejection now includes one ordered `reason` alongside the unchanged
  `decision_step`. Older servers may omit the reason. The error code,
  refresh rule and successful ack format remain unchanged.

## 3.5.0

- Guard rejections now include `decision_step`. Replan using a full observation
  at that step or later. Earlier servers may omit this field. No additional
  requests, capabilities or guaranteed extra frames are required.
- Encode integer fields as canonical decimal integers. Clients that emitted
  integral floats, exponents or negative zero must update their encoder.
  The reference server already rejected these spellings. The capture checker
  now enforces the same rule before numeric normalization.
- Require non-reuse of active IDs within an episode before wrap and prevent
  stale authorization after wrap. State hashes do not prove identity.

## 3.4.0

- Discover `action_precondition` and `include_before` in welcome capabilities.
  Use observation `episode_id` and `active_id` to guard an action group, with
  optional pose checks. A mismatch returns `precondition_failed`.
- Request `before` on successful action acks to recover the execution pose.
  The final step hash and individual move success have different meanings.
- Existing unguarded commands retain their behavior. Check capabilities before
  sending either option. Never retry a stale decision without its guard.

## 3.3.0

- Require bounded local flush of pending replies and final streaming snapshots
  on orderly shutdown. Treat missing replies as unknown outcomes across EOF.
- Define targeted snapshot replacement, shared final-step hashes, deterministic
  scheduling inputs and bounded event retention. Add temporal examples.
- Reject playable snapshots with paused or game-over flags. No new fields,
  message types or error codes. Existing v3 clients can connect. Check the
  welcome version before relying on the stronger shutdown contract.

## 3.2.1

- Enforce existing command variants, case-sensitive names, restart parameters,
  paired applied-state fields and playable snapshots. Use unsigned 64-bit
  sequence numbers and millisecond timestamps.
- Consume a command or control sequence once its envelope is valid, even
  when payload validation fails. An unparseable frame can report sequence 0.
- Require LF before dispatch. Clarify authorization at admission, control
  acknowledgement scope and ordering across observation delivery paths.
- No new message types or error codes. Clients relying on permissive parsing
  should check their messages against the schema and retry with a fresh sequence.

## 3.2.0

- Welcome carries `ruleset_id`: the implementation-defined stable identifier of
  the authoritative ruleset and its version, for example `guideline-ds-1.1.0`
- `protocol_version` covers the wire and lifecycle contract only. A ruleset
  change may leave it unchanged, so a client that pins expected gameplay
  behavior must compare `ruleset_id`
- Purely additive field: 3.1 clients that ignore unknown fields stay compatible

## 3.1.0

- Observations include current HUD chain state: `combo` and `back_to_back`
- Welcome `features` / `features_always` advertise `combo` and `back_to_back`
- Missing `combo` deserializes as `-1`; missing `back_to_back` deserializes as `false`

## 3.0.0

Current wire contract. Older protocol versions are not maintained.

- Observations carry a bounded ordered `events` array and `logical_step`
- Every ack has `correlation_seq`; successful game-command acks also have
  `applied_step` and `state_hash`
- Hello/welcome `protocol_version` is major 3; v2 clients (including those
  that used nullable `last_event`) are rejected
