# /// script
# dependencies = ["jsonschema>=4.18,<5"]
# ///
"""Check shared command vectors, documented examples and optional wire captures."""
import json
import sys
from pathlib import Path

from jsonschema import Draft7Validator

root = Path(__file__).resolve().parents[1]
schema = json.loads((root / "schema.json").read_text())
Draft7Validator.check_schema(schema)
validator = Draft7Validator(schema)
for line in (root / "conformance/commands.jsonl").read_text().splitlines():
    case = json.loads(line)
    if validator.is_valid(case["message"]) != case["valid"]:
        raise ValueError(f"command contract mismatch: {line}")
for line in (root / "SPEC.md").read_text().splitlines():
    if line.startswith("{"):
        message = json.loads(line)
        validator.validate(message)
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
            validator.validate(json.loads(line))
print("OK: schema, contract vectors, examples and supplied captures")
