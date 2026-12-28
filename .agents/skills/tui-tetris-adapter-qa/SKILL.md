---
name: tui-tetris-adapter-qa
description: "Use when changing or auditing tui-tetris Adapter messages, TCP, lifecycle, observations, queues, logging, conformance tests or protocol documentation."
---

# TUI Adapter QA

Establish `protocol/adapter/VERSION`. In that package use `SPEC.md` for semantics, `schema.json` for messages, the selected profile for transport and `CHANGELOG.md` for migrations. Use `docs/adapter.md` as the index and `docs/adapter-tui-tetris.md` for local policy.

Use the relevant [contract and test boundaries](references/contract.md) for reviews and changes. Confirm a failing contract test before implementation. Preserve handshake, sequencing, deterministic observations, bounded reliable delivery, slow-client isolation and atomic broker updates.

For acceptance run [validation](references/validation.md), including the extended checks for lifecycle, reconnect, queues or task cleanup. TCP verification requires loopback access. Do not claim completion with skipped suites.
