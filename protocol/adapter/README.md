# Tetris AI Adapter Protocol

This directory is the single current protocol package. The current version is
recorded in `VERSION`; the current release notes are in `CHANGELOG.md`.

## Contents

- `SPEC.md`: normative, implementation-neutral wire and lifecycle contract.
- `schema.json`: machine-readable JSON Schema for protocol messages.
- `profiles/tcp-json-lines.md`: TCP newline-delimited JSON transport profile.
- `conformance/adapter_verify.py`: online checks using the shared schema,
  raw decoder, cross-field rules and request context.
- `conformance/test_client.py`: negative reply and message-order tests.
- `conformance/integer-frames.tsv`: expected validity, a tab, then raw JSON.
  Parse the bytes after the tab directly. Re-encoding can erase spelling
  differences. Use the bundled checker alongside Draft 7 for captures.
- `conformance/errors.jsonl`: shared error shape and guard diagnostic vectors.
- `conformance/commands.jsonl`: shared positive and negative command vectors.
- `conformance/versions.jsonl`: expected 3.x compatibility for version strings
  in hello and welcome. The live release probe still checks the exact release.
- `conformance/welcomes.jsonl`: observer handshake examples covering
  alternative mode sets, promotion policies and inconsistent capabilities.
- `conformance/check_schema.py`: Draft 7 schema, examples, vectors and optional
  JSON-Lines capture validation. Run `uv run conformance/check_schema.py` with
  optional capture paths. The checker rejects duplicate members and
  checks interval order, feature unions, ACK correlation, nested poses and observation
  invariants. Supply valid protocol frames in captures. A frame check cannot
  establish request ordering or capabilities negotiated earlier.
- `CHANGELOG.md`: protocol changes relevant to implementers.
- `VERSION`: current protocol version.

## Upgrade policy

Maintain only this latest protocol package. When the protocol changes, update the existing files in place,
bump `VERSION` according to semantic versioning,
and add an entry to `CHANGELOG.md`. Do not create per-version directories.

After publishing an upgrade, notify dependent projects and their agents so they
can review the changelog and align promptly. Dependent projects should record
the protocol version they currently implement; they do not need to copy this
package or pin a release directory.

Canonical source repository:
<https://github.com/lgn21st/tui-tetris>.

## Verification

Both checkers use jsonschema 4.18–4.x. Use uv to resolve the inline
dependencies. The python3 CLI also delegates to uv if jsonschema is missing.
Run the client regression tests, then run the live probe against a dedicated
adapter instance. The probe takes control and restarts the game.

```bash
uv run conformance/test_client.py
uv run conformance/adapter_verify.py all --host 127.0.0.1 --port 7777
```

The probe issues one request at a time and tracks at most 256 outstanding
step hashes. It stops if the history fills instead of losing conflicting
evidence. These limits apply only to the probe.

The bundled client checks the exact release in `VERSION`. A general observer
can accept compatible 3.x peers using their advertised capabilities. In
JavaScript, parse integer tokens losslessly before converting large values to
`BigInt`. Emit integer tokens on the wire, including values above 2^53 − 1.

The bundled client exercises selected portable happy paths: readiness, control
claim, restart, guarded action acceptance, rejection and refresh, pre-action poses, applied-state acknowledgements and fixed-seed gameplay checkpoints.
The `actions` check exercises height acceptance and rejection when
`action_y_range` is advertised. It also runs in `all` and requires the capabilities
`action_precondition` and `include_before`. For adapters without these extensions,
run the other supported checks individually. The restart, actions and determinism
checks require action mode. A place-only peer can run ready and claim.
The probe checks explicitly requested roles before sending gameplay commands.
With `auto`, it uses the assigned role. A controller request can legitimately yield an
observer on a busy server. The `determinism` command compares persistent
checkpoints at piece boundaries within one ruleset. Network scheduling,
gravity and coalescing can change the sampled states. Investigate a difference
by replaying identical inputs at identical ticks under a controlled clock.
`--pieces N` requests N hard drops per run or stops at game over. The initial
checkpoint is separate. Exact timers, events and
hashes across runs require a controlled logical clock. Passing it does not constitute full protocol conformance.
Implementers MUST also cover the normative matrix in `SPEC.md`, including
sequencing, authorization, atomic placement, backpressure, slow-client
isolation, and reconnect behavior. Each project must separately test its
process lifecycle, resource limits, internal queues, logging, and
implementation-specific concurrency behavior in its implementation profile.
