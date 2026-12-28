## Validate

```bash
cargo test -p tetris-adapter --lib
cargo test --test adapter_acceptance_test
cargo test --test adapter_e2e_test
cargo test --test adapter_closed_loop_test
cargo test --test adapter_docs_test
cargo test --test adapter_observation_no_alloc_gate_test
cargo test --lib observe::
cargo test --test architecture_boundary_test
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

Also confirm the current conformance entry points load:

```bash
python3 scripts/adapter_verify.py --help
python3 protocol/adapter/conformance/adapter_verify.py --help
```

For lifecycle, reconnect, queue, or task-cleanup changes, also run:

```bash
cargo test --test adapter_closed_loop_test closed_loop_long_run_200_episodes -- --ignored --exact
```

If the environment forbids localhost binds, rerun TCP suites with loopback permission. Never skip them and claim adapter completion.
