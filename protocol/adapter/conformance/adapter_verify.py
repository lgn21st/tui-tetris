#!/usr/bin/env python3
"""Stdlib-only conformance client for Tetris AI Adapter Protocol 3.6.2."""

from __future__ import annotations

import argparse
import json
import re
import socket
import sys
import time
from collections.abc import Callable
from decimal import Decimal
from typing import Any

PROTOCOL_VERSION = "3.6.2"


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


GUARD_REASONS = (
    "identity_exhausted", "episode_mismatch", "no_active", "active_id_mismatch",
    "x_mismatch", "rotation_mismatch", "y_mismatch",
)


def validate_pose(owner: dict[str, Any], *, before: bool) -> None:
    # An observation can predate active_id support. A requested before
    # snapshot always carries both IDs and an explicit active member.
    for key in ("episode_id", "active_id"):
        if key == "active_id" and not before and key not in owner:
            continue
        value = owner.get(key)
        if type(value) is not int or not 0 <= value <= 0xFFFFFFFF:
            raise ValueError(f"invalid or missing {key}")
    if before and "active" not in owner:
        raise ValueError("missing before.active")
    piece = owner.get("active")
    if piece is None:
        return
    if not isinstance(piece, dict):
        raise ValueError("active must be an object or null")
    if piece.get("kind") not in ("i", "o", "t", "s", "z", "j", "l"):
        raise ValueError("invalid active.kind")
    if piece.get("rotation") not in ("north", "east", "south", "west"):
        raise ValueError("invalid active.rotation")
    for key in ("x", "y"):
        value = piece.get(key)
        if type(value) is not int or not -128 <= value <= 127:
            raise ValueError(f"invalid active.{key}")


def validate_reply(message: dict[str, Any]) -> None:
    if not {"type", "seq", "ts"} <= message.keys():
        raise ValueError("incomplete reply envelope")
    kind = message["type"]
    if kind == "welcome":
        caps = message.get("capabilities")
        if not isinstance(caps, dict):
            raise ValueError("expected welcome capabilities")
        for flag in ("action_precondition", "action_y_range", "include_before"):
            if flag in caps and type(caps[flag]) is not bool:
                raise ValueError(f"invalid capability: {flag}")
        if caps.get("action_y_range") and not caps.get("action_precondition"):
            raise ValueError("action_y_range requires action_precondition")
        modes = caps.get("command_modes")
        if not isinstance(modes, list) or any(mode not in ("action", "place") for mode in modes):
            raise ValueError("invalid command modes")
        policy = caps.get("control_policy")
        order = policy.get("promotion_order") if isinstance(policy, dict) else None
        if not isinstance(order, str) or not order:
            raise ValueError("missing promotion order")
        for key in ("features", "features_always", "features_optional"):
            if not isinstance(caps.get(key), list) or not all(isinstance(f, str) for f in caps[key]):
                raise ValueError(f"invalid capability list: {key}")
        if set(caps["features"]) != set(caps["features_always"]).union(caps["features_optional"]):
            raise ValueError("inconsistent feature union")
    if kind == "ack":
        if message.get("status") != "ok" or message.get("seq") != message.get("correlation_seq"):
            raise ValueError("invalid ack status or correlation")
        if ("state_hash" in message) != ("applied_step" in message):
            raise ValueError("applied_step and state_hash must occur together")
        if "before" in message:
            if "applied_step" not in message or not isinstance(message["before"], dict):
                raise ValueError("before requires an applied ack and a pose object")
            validate_pose(message["before"], before=True)
    if kind in ("ack", "observation") and "state_hash" in message:
        digest = message["state_hash"]
        if not isinstance(digest, str) or not re.fullmatch("[0-9a-f]{16}", digest):
            raise ValueError("invalid state hash")
    if kind == "observation":
        validate_observation(message)
    rejected = kind == "error" and message.get("code") == "precondition_failed"
    if rejected != ("reason" in message) or (rejected and message["reason"] not in GUARD_REASONS):
        raise ValueError("invalid or missing guard reason")
    if rejected != ("decision_step" in message):
        raise ValueError("decision_step belongs only on guard rejections and is required there")
    if kind == "error" and {"before", "applied_step", "state_hash"} & message.keys():
        raise ValueError("error carries successful application fields")
    for key in ("seq", "ts", "correlation_seq", "logical_step", "applied_step", "decision_step"):
        if key in message and (type(message[key]) is not int or not 0 <= message[key] <= 0xFFFFFFFFFFFFFFFF):
            raise ValueError(f"invalid unsigned integer: {key}")


class AdapterClient:
    def __init__(self, host: str, port: int, timeout: float) -> None:
        self.sock = socket.create_connection((host, port), timeout=timeout)
        self.sock.settimeout(timeout)
        self.reader = self.sock.makefile("rb")
        self.timeout = timeout
        self.last_seq = -1
        self.last_step = -1
        self.latest = None
        self.expect_active_id = False
        self.command_modes: list[str] = []

    def close(self) -> None:
        self.reader.close()
        self.sock.close()

    def send(self, message: dict[str, Any]) -> None:
        if message["type"] == "command" and message["mode"] not in self.command_modes:
            raise RuntimeError(f"server does not advertise {message['mode']} mode")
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
        if message.get("type") == "observation":
            if self.expect_active_id and "active_id" not in message:
                raise RuntimeError("missing negotiated active_id")
            if message["seq"] <= self.last_seq or message["logical_step"] < self.last_step:
                raise RuntimeError("stale observation")
            self.last_seq = message["seq"]
            self.last_step = message["logical_step"]
            self.latest = message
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
        ruleset_id = welcome.get("ruleset_id")
        if not isinstance(ruleset_id, str) or not ruleset_id:
            raise RuntimeError(f"welcome is missing a non-empty ruleset_id: {welcome}")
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


def validate_observation(message: dict[str, Any]) -> None:
    required = {
        "type", "seq", "ts", "playable", "paused", "game_over", "episode_id",
        "seed", "piece_id", "step_in_piece", "board", "board_id", "next",
        "next_queue", "can_hold", "logical_step", "events", "state_hash",
        "score", "level", "lines", "timers", "combo", "back_to_back",
    }
    missing = sorted(required.difference(message))
    if missing:
        raise RuntimeError(f"observation missing fields: {missing}")
    validate_pose(message, before=False)
    if message["playable"] and (message["paused"] or message["game_over"] or not isinstance(message.get("active"), dict)):
        raise RuntimeError("inconsistent playable observation")
    board = message["board"]
    if not isinstance(board, dict):
        raise RuntimeError("observation board is not an object")
    cells = board.get("cells")
    if (type(board.get("width")) is not int or type(board.get("height")) is not int
            or board["width"] != 10 or board["height"] != 20):
        raise RuntimeError("observation board dimensions are not 10x20")
    if not isinstance(cells, list) or len(cells) != 20 or any(not isinstance(row, list) or len(row) != 10 for row in cells):
        raise RuntimeError("observation cells are not a 20x10 matrix")
    if any(type(cell) is not int or not 0 <= cell <= 7 for row in cells for cell in row):
        raise RuntimeError("invalid board cell")
    queue = message["next_queue"]
    if not isinstance(queue, list) or len(queue) != 5 or message["next"] != queue[0]:
        raise RuntimeError("next/next_queue invariant failed")
    events = message["events"]
    if not isinstance(events, list) or len(events) > 4:
        raise RuntimeError("events is not a bounded array")


def verify_ready(args: argparse.Namespace) -> None:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        welcome, observation = client.hello(role="observer", stream=True)
        if welcome.get("role") != "observer":
            raise RuntimeError(f"observer role was not preserved: {welcome}")
        assert observation is not None
    finally:
        client.close()


def verify_claim(args: argparse.Namespace) -> None:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        welcome, _ = client.hello(role="controller", stream=False)
        if welcome.get("role") != "controller":
            raise RuntimeError(f"controller was not assigned: {welcome}")
        client.send({"type": "control", "seq": 2, "ts": now_ms(), "action": "claim"})
        ack = client.wait_for(lambda message: message.get("type") == "ack" and message.get("seq") == 2)
        if "applied_step" in ack:
            raise RuntimeError("invalid control ack")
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
            if message.get("seq") != request["seq"] or "applied_step" not in message:
                raise RuntimeError(f"invalid command ack: {message}")
            ack = message
        if message.get("type") == "observation" and matches(message):
            observation = message
        if ack and observation and observation["logical_step"] >= ack["applied_step"]:
            if (observation["logical_step"] == ack["applied_step"]
                    and observation["state_hash"] != ack["state_hash"]):
                raise RuntimeError("ack and observation disagree for the same step")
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


def collect_signature(args: argparse.Namespace, seed: int, pieces: int) -> list[dict[str, Any]]:
    client = AdapterClient(args.host, args.port, args.timeout)
    try:
        _, baseline = client.hello(role="controller", stream=True)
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
        return signature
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
    first = collect_signature(args, args.seed, args.pieces)
    time.sleep(0.05)
    second = collect_signature(args, args.seed, args.pieces)
    if first != second:
        index = next((i for i, (a, b) in enumerate(zip(first, second)) if a != b), min(len(first), len(second)))
        raise RuntimeError(f"seeded gameplay differs at checkpoint {index}")


def expect_rejection(client: AdapterClient, seq: int, reason: str, minimum_step: int) -> int:
    deadline = time.monotonic() + client.timeout
    while time.monotonic() < deadline:
        reply = client.read()
        if reply["type"] == "observation":
            continue
        if (reply["type"] != "error" or reply["seq"] != seq
                or reply.get("reason") != reason or reply["decision_step"] < minimum_step):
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
        ack = client.wait_for(lambda m: m["type"] == "ack" and m["seq"] == 3)
        before = ack["before"]
        if before["active"] is None or any(before[key] != value for key, value in identity.items()):
            raise RuntimeError(f"wrong pre-action identity: {ack}")
        client.send(dict(command(4, ["hardDrop"]), precondition=identity))
        step = expect_rejection(client, 4, "active_id_mismatch", ack["applied_step"])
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
            expect_rejection(client, 5, "y_mismatch", fresh["logical_step"])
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
