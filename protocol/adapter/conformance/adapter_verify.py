#!/usr/bin/env python3
# /// script
# dependencies = ["jsonschema>=4.18,<5"]
# ///
"""Conformance client for Tetris AI Adapter Protocol 3.6.4."""

from __future__ import annotations

import argparse
import json
import importlib.util
import os
from pathlib import Path
import socket
import sys
import time
from collections.abc import Callable
from decimal import Decimal
from typing import Any

# Keep the python3 entry point usable with the same uv environment as check_schema.
if __name__ == "__main__" and importlib.util.find_spec("jsonschema") is None:
    os.execvp("uv", ["uv", "run", str(Path(__file__).resolve()), *sys.argv[1:]])

from jsonschema import Draft7Validator

PROTOCOL_VERSION = "3.6.4"


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON member: {key}")
        result[key] = value
    return result


def invalid_constant(token):
    raise ValueError(f"invalid JSON constant: {token}")


def load_frame(raw):
    # Draft 7 accepts integral floats. Preserve non-integer tokens as Decimal
    # so the integer checker cannot silently accept 3.0, 3e0 or negative zero.
    return json.loads(raw, object_pairs_hook=unique_object, parse_constant=invalid_constant,
                      parse_float=Decimal,
                      parse_int=lambda s: Decimal(s) if s == "-0" else int(s))


SCHEMA = json.loads((Path(__file__).resolve().parents[1] / "schema.json").read_text())
VALIDATOR = Draft7Validator(SCHEMA)
GUARD_REASONS = SCHEMA["definitions"]["error"]["properties"]["reason"]["enum"]


def validate_reply(message: dict[str, Any]) -> None:
    kind = message.get("type")
    if kind not in ("welcome", "ack", "error", "observation"):
        raise ValueError("expected a server reply")
    error = next(VALIDATOR.iter_errors(message), None)
    if error:
        # Report the failing field in the relevant oneOf branch.
        branch = SCHEMA["oneOf"].index({"$ref": f"#/definitions/{kind}"})
        detail = next((e for e in error.context if e.schema_path[0] == branch), error)
        raise ValueError(f"{kind} {detail.json_path}: {detail.message[:160]}")
    if kind == "welcome":
        caps = message["capabilities"]
        if set(caps["features"]) != set(caps["features_always"]).union(caps["features_optional"]):
            raise ValueError("inconsistent feature union")
        if (message["role"] == "controller") != (message["client_id"] == message["controller_id"]):
            raise ValueError("inconsistent controller identity")
    if kind == "ack" and message["seq"] != message["correlation_seq"]:
        raise ValueError("invalid ack correlation")
    if kind == "observation" and message["next"] != message["next_queue"][0]:
        raise ValueError("next/next_queue invariant failed")


def check_ack(request, ack):
    game = request["type"] == "command"
    if game != ("applied_step" in ack):
        raise ValueError("wrong ack kind")
    if request.get("include_before", False) != ("before" in ack):
        raise ValueError("before does not match request")
    guard = request.get("precondition")
    if not guard or "before" not in ack:
        return
    before = ack["before"]
    active = before["active"]
    if active is None or any(before[key] != guard[key] for key in ("episode_id", "active_id")):
        raise ValueError("pre-action identity violates guard")
    if any(key in guard and active[key] != guard[key] for key in ("x", "y", "rotation")):
        raise ValueError("pre-action pose violates guard")
    interval = guard.get("y_range")
    if interval and not interval["min"] <= active["y"] <= interval["max"]:
        raise ValueError("pre-action height violates guard")


class AdapterClient:
    def __init__(self, host: str, port: int, timeout: float) -> None:
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.reader = self.sock.makefile("rb")
        self.timeout = timeout
        self.role = None
        self.pending = None
        self.hashes: dict[int, str] = {}
        self.last_seq = -1
        self.last_step = -1
        self.last_applied = -1
        self.latest = None
        self.expect_active_id = False
        self.command_modes: list[str] = []

    def close(self) -> None:
        self.reader.close()
        self.sock.close()

    def send(self, message: dict[str, Any]) -> None:
        if message["type"] == "command" and self.role != "controller":
            raise RuntimeError("game commands require controller authority")
        if message["type"] == "command" and message["mode"] not in self.command_modes:
            raise RuntimeError(f"server does not advertise {message['mode']} mode")
        if self.pending is not None:
            raise RuntimeError("probe supports one outstanding request")
        # Freeze the bound before intervening observations can advance it.
        self.pending = (message, max(self.last_step, self.last_applied))
        payload = json.dumps(message, separators=(",", ":")) + "\n"
        self.sock.sendall(payload.encode("utf-8"))

    def read(self) -> dict[str, Any]:
        line = self.reader.readline(65538)
        if not line:
            raise RuntimeError("adapter closed the connection")
        if not line.endswith(b"\n") or len(line) > 65537:
            raise RuntimeError("incomplete or oversized frame")
        message = load_frame(line.decode("utf-8"))
        if not isinstance(message, dict):
            raise RuntimeError("adapter message is not a JSON object")
        validate_reply(message)
        kind = message["type"]
        if self.role is None and kind not in ("welcome", "error"):
            raise ValueError("reply before welcome")
        if kind != "observation":
            if self.pending is None:
                raise ValueError("unsolicited reply")
            request, completed = self.pending
            if message["seq"] != request["seq"]:
                raise ValueError("unsolicited or miscorrelated reply")
            if kind == "welcome":
                if self.role is not None or request["type"] != "hello":
                    raise ValueError("unexpected welcome")
                self.role = message["role"]
            elif kind == "ack":
                check_ack(request, message)
                if request["type"] == "control":
                    self.role = "controller" if request["action"] == "claim" else "observer"
            if kind == "error" and "decision_step" in message and "precondition" not in request:
                raise ValueError("guard rejection for unguarded request")
            if kind in ("ack", "error"):
                step = message.get("applied_step" if kind == "ack" else "decision_step")
                if step is not None and step <= completed:
                    raise ValueError(f"result at {step} refers to a step already completed at send")
                if kind == "ack" and step is not None:
                    self.last_applied = step
            self.pending = None
        if kind == "observation":
            if self.expect_active_id and "active_id" not in message:
                raise RuntimeError("missing negotiated active_id")
            if message["seq"] <= self.last_seq or message["logical_step"] < self.last_step:
                raise RuntimeError("stale observation")
            self.last_seq = message["seq"]
            self.last_step = message["logical_step"]
            self.latest = message
        if "state_hash" in message and kind in ("observation", "ack"):
            step = message["logical_step"] if kind == "observation" else message["applied_step"]
            digest = message["state_hash"]
            if self.hashes.setdefault(step, digest) != digest:
                raise ValueError(f"conflicting state hashes at step {step}")
        # Retain observations while a game reply is outstanding. After any
        # result (including an error), only the latest and future hashes matter.
        if self.pending is None or self.pending[0]["type"] != "command":
            self.hashes = {k: v for k, v in self.hashes.items() if k >= self.last_step}
        if len(self.hashes) > 256:
            raise RuntimeError("probe exceeded pending step history")
        return message

    def wait_for(self, predicate: Callable[[dict[str, Any]], bool]) -> dict[str, Any]:
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            message = self.read()
            if message.get("type") == "error":
                raise RuntimeError(f"adapter error: {message}")
            if predicate(message):
                return message
        raise TimeoutError("timed out waiting for adapter message")

    def hello(self, *, role: str, stream: bool) -> tuple[dict[str, Any], dict[str, Any] | None]:
        self.send(
            {
                "type": "hello",
                "seq": 1,
                "ts": now_ms(),
                "client": {"name": "adapter-verify", "version": "1.0.0"},
                "protocol_version": PROTOCOL_VERSION,
                "formats": ["json"],
                "requested": {
                    "stream_observations": stream,
                    "command_mode": "action",
                    "role": role,
                },
            }
        )
        welcome = self.wait_for(lambda message: message.get("type") == "welcome")
        if welcome.get("seq") != 1 or welcome.get("protocol_version") != PROTOCOL_VERSION:
            raise RuntimeError("wrong welcome sequence or protocol release")
        if role != "auto" and welcome["role"] != role:
            raise RuntimeError(f"probe requires {role}, assigned {welcome['role']}")
        caps = welcome["capabilities"]
        self.command_modes = caps["command_modes"]
        self.expect_active_id = any(caps.get(key) is True for key in ("action_precondition", "include_before"))
        observation = None
        if stream:
            observation = self.wait_for(lambda message: message.get("type") == "observation")
        return welcome, observation


def now_ms() -> int:
    return int(time.time() * 1000)


def command(seq: int, actions: list[str], seed: int | None = None) -> dict[str, Any]:
    message: dict[str, Any] = {
        "type": "command",
        "seq": seq,
        "ts": now_ms(),
        "mode": "action",
        "actions": actions,
    }
    if seed is not None:
        message["restart"] = {"seed": seed}
    return message


def verify_ready(args: argparse.Namespace) -> None:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        _, observation = client.hello(role="observer", stream=True)
        assert observation is not None
    finally:
        client.close()


def verify_claim(args: argparse.Namespace) -> None:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        client.hello(role="controller", stream=False)
        client.send({"type": "control", "seq": 2, "ts": now_ms(), "action": "claim"})
        client.wait_for(lambda message: message["type"] == "ack")
    finally:
        client.close()


def apply_and_observe(client: AdapterClient, request: dict[str, Any],
                      matches: Callable[[dict[str, Any]], bool]) -> dict[str, Any]:
    """Accept either delivery order. Coalescing may skip the acknowledged step."""
    client.send(request)
    ack = observation = None
    deadline = time.monotonic() + client.timeout
    while time.monotonic() < deadline:
        message = client.read()
        if message.get("type") == "error":
            raise RuntimeError(f"command failed: {message}")
        if message.get("type") == "ack":
            ack = message
        if message.get("type") == "observation":
            observation = message if matches(message) else None
        if ack and observation and observation["logical_step"] >= ack["applied_step"]:
            return observation
    raise TimeoutError("expected an applied ack and a corresponding observation")


def restart_episode(client: AdapterClient, baseline: dict[str, Any], seed: int) -> dict[str, Any]:
    return apply_and_observe(
        client, command(2, ["restart"], seed),
        lambda obs: obs["episode_id"] != baseline["episode_id"] and obs["seed"] == seed and obs["playable"],
    )


def checkpoint(obs: dict[str, Any]) -> dict[str, Any]:
    # Real-time runs can sample different ticks. Compare persistent gameplay
    # effects at piece boundaries, leaving timer/event identity to fixed-step tests.
    fields = ("board", "hold", "can_hold", "next_queue", "score", "level", "lines",
              "combo", "back_to_back", "paused", "game_over")
    return {key: obs.get(key) for key in fields}


def collect_signature(args: argparse.Namespace, seed: int, pieces: int) -> tuple[str, list[dict[str, Any]]]:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        welcome, baseline = client.hello(role="controller", stream=True)
        assert baseline is not None
        current = restart_episode(client, baseline, seed)
        signature = [checkpoint(current)]
        for seq in range(3, pieces + 3):
            if current["game_over"]:
                break
            episode, piece = current["episode_id"], current["piece_id"]
            current = apply_and_observe(
                client, command(seq, ["hardDrop"]),
                lambda obs: obs["episode_id"] == episode and (obs["game_over"] or obs["piece_id"] != piece),
            )
            signature.append(checkpoint(current))
        return welcome["ruleset_id"], signature
    finally:
        client.close()


def verify_restart(args: argparse.Namespace) -> None:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        _, baseline = client.hello(role="controller", stream=True)
        assert baseline is not None
        restart_episode(client, baseline, args.seed)
    finally:
        client.close()


def verify_determinism(args: argparse.Namespace) -> None:
    rules, first = collect_signature(args, args.seed, args.pieces)
    time.sleep(0.05)
    other_rules, second = collect_signature(args, args.seed, args.pieces)
    if rules != other_rules:
        raise RuntimeError("incomparable checkpoints: ruleset changed between runs")
    if first != second:
        index = next((i for i, (a, b) in enumerate(zip(first, second)) if a != b), min(len(first), len(second)))
        raise RuntimeError(f"live checkpoint {index} differs; reproduce with identical application steps and ticks")


def expect_rejection(client: AdapterClient, seq: int, reason: str) -> int:
    deadline = time.monotonic() + client.timeout
    while time.monotonic() < deadline:
        reply = client.read()
        if reply["type"] == "observation":
            continue
        if (reply["type"] != "error" or reply["seq"] != seq
                or reply.get("reason") != reason):
            raise RuntimeError(f"invalid guard rejection: {reply}")
        return reply["decision_step"]
    raise TimeoutError(f"missing rejection for command {seq}")


def verify_actions(args: argparse.Namespace) -> None:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        welcome, baseline = client.hello(role="controller", stream=True)
        caps = welcome["capabilities"]
        if caps.get("action_precondition") is not True or caps.get("include_before") is not True:
            raise RuntimeError("guarded action verification requires both action capabilities")
        assert baseline is not None
        current = restart_episode(client, baseline, args.seed)
        identity = {key: current[key] for key in ("episode_id", "active_id")}
        guard = identity.copy()
        if caps.get("action_y_range") is True:
            guard["y_range"] = {"min": current["active"]["y"], "max": 127}
        client.send(dict(command(3, ["hardDrop"]), precondition=guard, include_before=True))
        client.wait_for(lambda m: m["type"] == "ack")
        client.send(dict(command(4, ["hardDrop"]), precondition=identity))
        step = expect_rejection(client, 4, "active_id_mismatch")
        # A sufficiently fresh snapshot may already have arrived.
        fresh = client.latest
        if fresh is None or fresh["logical_step"] < step:
            fresh = client.wait_for(lambda m: m["type"] == "observation" and m["logical_step"] >= step)
        if fresh["episode_id"] != current["episode_id"] or fresh["active_id"] == current["active_id"]:
            raise RuntimeError(f"expected a replacement after hard drop: {fresh}")
        if caps.get("action_y_range") is True:
            new_guard = {key: fresh[key] for key in identity}
            new_guard["y_range"] = {"min": -128, "max": -128}
            client.send(dict(command(5, []), precondition=new_guard))
            expect_rejection(client, 5, "y_mismatch")
    finally:
        client.close()


CHECKS = {
    "ready": verify_ready,
    "claim": verify_claim,
    "restart": verify_restart,
    "actions": verify_actions,
    "determinism": verify_determinism,
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("check", choices=[*CHECKS, "all"], nargs="?", default="all")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=7777)
    parser.add_argument("--timeout", type=float, default=2.0)
    parser.add_argument("--seed", type=int, default=123)
    parser.add_argument("--pieces", type=int, default=8, help="hard drops per run, stopping at game over")
    args = parser.parse_args()
    if args.pieces < 1:
        parser.error("--pieces must be positive")

    try:
        selected = CHECKS.items() if args.check == "all" else [(args.check, CHECKS[args.check])]
        for name, check in selected:
            check(args)
            print(f"OK: {name}")
            time.sleep(0.05)
    except (AssertionError, KeyError, OSError, RuntimeError, TypeError, ValueError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
