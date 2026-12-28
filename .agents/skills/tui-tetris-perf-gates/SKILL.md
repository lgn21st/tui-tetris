---
name: tui-tetris-perf-gates
description: "Use for tui-tetris hot-path changes, allocation checks, Criterion measurements, performance regressions and threshold reviews."
---

# TUI performance gates

Preserve correctness, determinism, fixed-step timing and protocol guarantees. Measure representative active workloads. Do not shift work outside the benchmark to claim a gain.

Use [benchmark methods](references/benchmarks.md) for the affected path and gate. For optimizations, compare the same workload against a named baseline, run correctness and allocation checks, repeat noisy comparisons and run the full benchmark immediately before the absolute gate. Apply the regression and threshold criteria before adjusting limits.

Report comparable results, statistical significance, allocation and absolute gate outcomes, and environment limitations.
