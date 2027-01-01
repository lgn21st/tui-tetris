# Development Workflow

Every behavioral change moves through the dependency graph in this order. A
later layer may project or transport behavior, but it may not redefine it.

All workspace packages compile as Rust Edition 2024, and the workspace uses
Cargo dependency resolver 3. Keep those settings aligned when adding packages;
`tests/architecture_boundary_test.rs` enforces the invariant through Cargo
metadata.

Shared third-party and path dependency versions belong in
`[workspace.dependencies]`; member manifests select only the dependencies and
features they actually use. Import APIs from the crate that owns them rather
than adding cross-layer reexports.

1. **Rules** — change the written rule/timing contract and add a failing
   characterization test.
2. **Core** — implement deterministic state transitions in `tetris-core`; no
   terminal, network, async, serialization, or wall-clock dependencies.
3. **Session and replay** — expose behavior through `StepInput → Transition`,
   record a TTR2 `StepRecord`, and verify an equal-seed replay trajectory.
4. **Adapter** — map authenticated protocol commands to the session and project
   immutable snapshots; correlated replies use the originating responder.
5. **Terminal** — map input into queued commands and render snapshots only.

Required local gate before handoff:

```bash
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
git diff --check
```

When a replay mismatch occurs, save `ReplayTape::minimal_failure_prefix` rather
than a full long trajectory; it contains the first divergent step and is the
smallest prefix needed to reproduce the failure.

## Adapter lifecycle checks

Run the workspace suite with loopback access for acceptance, end-to-end,
stress and closed-loop coverage. For lifecycle, queue or reconnect changes,
also run the ignored 200-episode test:

```bash
cargo test --test adapter_closed_loop_test closed_loop_long_run_200_episodes -- --ignored --exact
```

Use `tests/adapter_e2e_test.rs` for live batches and broadcast cadence.
The controlled clock in `tests/support/mod.rs` requests snapshots explicitly
with streaming disabled. See [local protocol checks](adapter-tui-tetris.md#local-verification)
for testing a running server.

For protocol changes, run `uv run protocol/adapter/conformance/check_schema.py`, `uv run protocol/adapter/conformance/test_client.py`
and the live verification in [the implementation profile](adapter-tui-tetris.md#local-verification).
The Rust parser and Draft 7 validator consume the same command vectors.

## Hot-path checks

Inspect the workload in `benches/game_logic.rs` and the allocation tests in
`tests/*no_alloc_gate_test.rs`. Exercise active state and warm reusable buffers.
The `active_render_decision` benchmark measures only the throttle decision.
`session_command_batch_16ms` measures one local move without TCP.

Record the commit, toolchain and machine conditions. Save a named baseline
before editing, then repeat the same filter after correctness and allocation
tests pass. For example, run the first command before the change and the
second after it. Run the full suite immediately before the absolute gate
so it reads fresh estimates.

```bash
cargo bench --bench game_logic -- active_render_decision --save-baseline before-change
cargo bench --bench game_logic -- active_render_decision --baseline before-change
cargo bench --bench game_logic
python3 scripts/bench_gate.py
```

The gate checks absolute medians. For noisy results, repeat the same comparison
twice, check unrelated workloads for machine-wide drift and report Criterion
significance. Trace a repeatable slowdown to the measured code before attributing
it to a change. Adjust thresholds only for a changed workload or documented
measurements across supported environments.
