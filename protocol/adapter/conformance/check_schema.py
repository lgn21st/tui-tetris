# /// script
# dependencies = ["jsonschema>=4.18,<5"]
# ///
"""Check shared command vectors, documented examples and optional wire captures."""
import sys
from pathlib import Path

from jsonschema import Draft7Validator

from adapter_verify import GUARD_REASONS, SCHEMA, VALIDATOR as validator, load_frame, validate_reply


def valid_frame(message):
    if isinstance(message, dict) and message.get("type") in ("welcome", "observation", "ack", "error"):
        try:
            validate_reply(message)
        except ValueError:
            return False
        return True
    if not validator.is_valid(message):
        return False
    # Draft 7 cannot compare two sibling fields.
    if message["type"] == "command" and message["mode"] == "action":
        interval = message.get("precondition", {}).get("y_range")
        if interval is not None:
            return interval["min"] <= interval["max"]
    return True


def require_invalid_reply(message):
    if validator.is_valid(message):
        raise ValueError(f"schema accepted invalid reply: {message}")
    try:
        validate_reply(message)
    except (ValueError, RuntimeError):
        return
    raise ValueError(f"live checker accepted invalid reply: {message}")


def check_pose(message):
    # Exercise the same raw numeric tokens in both pose locations.
    ack = message["type"] == "ack"
    owner = message["before"] if ack else message
    active = owner["active"]

    def frame(**fields):
        updated = {**owner, **fields}
        return {**message, "before": updated} if ack else updated

    for key in ("x", "y"):
        for token in ("3.0", "3e0", "-0", "false", "true", "null", '"3"', "-129", "128"):
            require_invalid_reply(frame(active={**active, key: load_frame(token)}))
    for key, value in (("kind", "T"), ("rotation", "up"), ("kind", []), ("rotation", {})):
        require_invalid_reply(frame(active={**active, key: value}))
    for key in ("kind", "rotation", "x", "y"):
        require_invalid_reply(frame(active={k: v for k, v in active.items() if k != key}))
    for key in ("episode_id", "active_id"):
        for token in ("false", "1.0", "-1", "4294967296", "null"):
            require_invalid_reply(frame(**{key: load_frame(token)}))
    require_invalid_reply(frame(active=[]))
    for x, y in ((-128, 127), (127, -128)):
        if not valid_frame(frame(active={**active, "x": x, "y": y}, episode_id=0, active_id=4294967295)):
            raise ValueError("valid pose boundary rejected")
    if ack:
        require_invalid_reply({**message, "before": None})
        for key in ("episode_id", "active_id", "active"):
            require_invalid_reply({**message, "before": {k: v for k, v in owner.items() if k != key}})
        if not valid_frame(frame(active=None)):
            raise ValueError("explicitly absent pre-action piece rejected")
    else:
        require_invalid_reply(frame(active=None))
        if not valid_frame(frame(playable=False, paused=True, active=None)):
            raise ValueError("paused observation with no piece rejected")


root = Path(__file__).resolve().parents[1]
Draft7Validator.check_schema(SCHEMA)
for line in (root / "conformance/integer-frames.tsv").read_text().splitlines():
    expected, raw = line.split("\t", 1)
    try:
        accepted = valid_frame(load_frame(raw))
    except ValueError:
        accepted = False
    if accepted != (expected == "valid"):
        raise ValueError(f"integer wire mismatch: {raw}")
for name in ("commands.jsonl", "welcomes.jsonl", "errors.jsonl"):
    for line in (root / "conformance" / name).read_text().splitlines():
        case = load_frame(line)
        if valid_frame(case["message"]) != case["valid"]:
            raise ValueError(f"contract mismatch: {line}")
for line in (root / "SPEC.md").read_text().splitlines():
    if line.startswith("{"):
        message = load_frame(line)
        if not valid_frame(message):
            raise ValueError(f"invalid example: {message}")
        if "state_hash" in message:
            require_invalid_reply({**message, "state_hash": "0" * 16 + "\n"})
        if message["type"] in ("hello", "welcome"):
            for row in (root / "conformance/versions.jsonl").read_text().splitlines():
                case = load_frame(row)
                if validator.is_valid({**message, "protocol_version": case["version"]}) != case["valid"]:
                    raise ValueError(f'{message["type"]} version mismatch: {row}')
        if message["type"] == "welcome":
            if valid_frame({**message, "seq": load_frame("1.0")}):
                raise ValueError("non-integer welcome sequence accepted")
            caps = message["capabilities"]
            legacy = {k: v for k, v in caps.items() if k != "action_y_range"}
            for flags in (legacy, {**legacy, "action_y_range": False}):
                example = {**message, "capabilities": flags}
                validator.validate(example)
                validate_reply(example)
            for overrides in ({"action_y_range": 1},
                              {"action_y_range": True, "action_precondition": False}):
                require_invalid_reply({**message, "capabilities": {**caps, **overrides}})
        if message["type"] == "ack":
            if valid_frame({**message, "correlation_seq": message["seq"] + 1}):
                raise ValueError("mismatched ACK correlation accepted")
            require_invalid_reply({k: v for k, v in message.items() if k not in ("seq", "correlation_seq")})
            require_invalid_reply({k: v for k, v in message.items() if k != "ts"})
            require_invalid_reply({**message, "state_hash": 1234567890123456})
            require_invalid_reply({k: v for k, v in message.items() if k != "applied_step"})
            require_invalid_reply({**message, "decision_step": 1})
            require_invalid_reply({**message, "reason": "y_mismatch"})
        if message.get("code") == "precondition_failed":
            for reason in GUARD_REASONS:
                example = {**message, "reason": reason}
                validator.validate(example)
                validate_reply(example)
            missing = {key: value for key, value in message.items() if key != "decision_step"}
            ordinary = {**missing, "code": "invalid_command"}
            require_invalid_reply(ordinary)
            del ordinary["reason"]
            validator.validate(ordinary)
            require_invalid_reply({key: value for key, value in message.items() if key != "reason"})
            require_invalid_reply({**message, "reason": "unknown"})
            for invalid in (missing, {**message, "code": "invalid_command"},
                            {**message, "applied_step": 1}, {**message, "state_hash": "0" * 16}):
                require_invalid_reply(invalid)
            for token in ("true", "-1", "-0", "3.0", "3e0", "18446744073709551616"):
                require_invalid_reply({**message, "decision_step": load_frame(token)})
        if message["type"] == "ack" and "before" in message:
            check_pose(message)
            control = {k: v for k, v in message.items() if k not in ("applied_step", "state_hash")}
            if validator.is_valid(control):
                raise ValueError("control ack accepted with before")
        if message["type"] == "error":
            pose = {"episode_id": 3, "active_id": 18, "active": None}
            if validator.is_valid({**message, "before": pose}):
                raise ValueError("error accepted with before")
        if message["type"] == "observation" and message["playable"]:
            check_pose(message)
            for key in ("width", "height"):
                board = message["board"]
                if valid_frame({**message, "board": {**board, key: load_frame(f"{board[key]}.0")}}):
                    raise ValueError(f"non-integer {key} accepted")
            if valid_frame({**message, "next": "i" if message["next"] != "i" else "o"}):
                raise ValueError("mismatched next piece accepted")
            for flag in ("paused", "game_over"):
                invalid = {**message, flag: True}
                if validator.is_valid(invalid):
                    raise ValueError(f"playable snapshot accepted with {flag}")
                validator.validate({**invalid, "playable": False})
for path in sys.argv[1:]:
    with open(path, encoding="utf-8") as capture:
        for line in capture:
            if not valid_frame(load_frame(line)):
                raise ValueError(f"invalid capture in {path}: {line}")
print("OK: schema, contract vectors, examples and supplied captures")
