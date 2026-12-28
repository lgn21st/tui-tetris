---
name: tui-tetris-dev
description: "Use for tui-tetris rules, session timing, input, terminal rendering, integration boundaries and related tests or documentation."
---

# TUI Tetris

Follow strict TDD. Confirm the intended failing test before implementation, then verify the affected subsystem and all applicable gates. Preserve assertions and unrelated changes. For documentation corrections use a consistency test where machine-checkable, otherwise verify examples, commands and links. Run the full repository validation in `AGENTS.md` before every commit.

Use [ownership and checks](references/development.md) for implementation, review and documentation changes. Preserve the deterministic 16 ms step, bounded catch-up, atomic command failures and allocation-free hot paths.

- Portable rules use `protocol/rules/SPEC.md`. Local timing and input use `docs/rules-spec.md`.
- Check `docs/architecture.md` for ownership and `docs/feature-matrix.md` and `docs/roadmap.md` for status.
- Use `tui-tetris-adapter-qa` for protocol, lifecycle, concurrency and backpressure. Use `tui-tetris-perf-gates` for hot paths or benchmarks.
