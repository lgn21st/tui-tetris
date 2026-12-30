# /// script
# dependencies = ["jsonschema>=4.18,<5"]
# ///
"""Check shared command vectors, documented examples and optional wire captures."""
import json
import sys
from pathlib import Path

from jsonschema import Draft7Validator

from adapter_verify import load_frame, validate_reply_steps


def require_invalid_reply(message):
    if validator.is_valid(message):
        raise ValueError(f"schema accepted invalid reply: {message}")
    try:
        validate_reply_steps(message)
    except ValueError:
        return
    raise ValueError(f"live checker accepted invalid reply: {message}")


root = Path(__file__).resolve().parents[1]
schema = json.loads((root / "schema.json").read_text())
Draft7Validator.check_schema(schema)
validator = Draft7Validator(schema)
for line in (root / "conformance/integer-frames.tsv").read_text().splitlines():
    expected, raw = line.split("\t", 1)
    if validator.is_valid(load_frame(raw)) != (expected == "valid"):
        raise ValueError(f"integer wire mismatch: {raw}")
for line in (root / "conformance/commands.jsonl").read_text().splitlines():
    case = load_frame(line)
    if validator.is_valid(case["message"]) != case["valid"]:
        raise ValueError(f"command contract mismatch: {line}")
for line in (root / "SPEC.md").read_text().splitlines():
    if line.startswith("{"):
        message = load_frame(line)
        validator.validate(message)
        validate_reply_steps(message)
        if message["type"] == "ack":
            require_invalid_reply({**message, "decision_step": 1})
        if message.get("code") == "precondition_failed":
            missing = {key: value for key, value in message.items() if key != "decision_step"}
            validator.validate({**missing, "code": "invalid_command"})
            for invalid in (missing, {**message, "code": "invalid_command"},
                            {**message, "applied_step": 1}, {**message, "state_hash": "0" * 16}):
                require_invalid_reply(invalid)
            for token in ("true", "-1", "-0", "3.0", "3e0", "18446744073709551616"):
                require_invalid_reply({**message, "decision_step": load_frame(token)})
        if message["type"] == "ack" and "before" in message:
            before = message["before"]
            validator.validate({**message, "before": {**before, "active": None}})
            control = {k: v for k, v in message.items() if k not in ("applied_step", "state_hash")}
            if validator.is_valid(control):
                raise ValueError("control ack accepted with before")
        if message["type"] == "error":
            pose = {"episode_id": 3, "active_id": 18, "active": None}
            if validator.is_valid({**message, "before": pose}):
                raise ValueError("error accepted with before")
        if message["type"] == "observation" and message["playable"]:
            for flag in ("paused", "game_over"):
                invalid = {**message, flag: True}
                if validator.is_valid(invalid):
                    raise ValueError(f"playable snapshot accepted with {flag}")
                validator.validate({**invalid, "playable": False})
for path in sys.argv[1:]:
    with open(path, encoding="utf-8") as capture:
        for line in capture:
            validator.validate(load_frame(line))
print("OK: schema, contract vectors, examples and supplied captures")
