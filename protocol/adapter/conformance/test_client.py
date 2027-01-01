# /// script
# dependencies = ["jsonschema>=4.18,<5"]
# ///
"""Replay short server traces against the real online client, without a game clock."""
import io
import json
import unittest
from pathlib import Path
from unittest.mock import patch

from adapter_verify import AdapterClient, apply_and_observe, command, load_frame, validate_reply


def example(kind):
    lines = (Path(__file__).resolve().parents[1] / "SPEC.md").read_text().splitlines()
    return next(load_frame(line) for line in lines if line.startswith('{"type":"' + kind + '"'))


WELCOME = example("welcome")
OBS = example("observation")
STEP = OBS["logical_step"] + 1
NEXT = dict(OBS, seq=OBS["seq"] + 1, logical_step=STEP)
ACK = dict(type="ack", seq=2, correlation_seq=2, ts=1, status="ok",
           applied_step=STEP, state_hash=NEXT["state_hash"])


class ClientTests(unittest.TestCase):
    def client(self, *frames):
        data = "".join(json.dumps(frame) + "\n" for frame in frames)
        with patch("socket.create_connection") as connect:
            connect.return_value.makefile.return_value = io.BytesIO(data.encode())
            client = AdapterClient("localhost", 7777, 1)
        self.addCleanup(client.close)
        return client

    def test_invalid_observations(self):
        for changes in [
            {"score": False}, {"level": 1.0}, {"timers": dict(OBS["timers"], drop_ms=False)},
            {"events": [{}]}, {"next_queue": [*OBS["next_queue"][:-1], "invalid"]},
            {"events": [None]}, {"combo": -2}, {"ghost_y": 128}, {"playable": 1},
            {"hold": "bad"}, {"seed": True}, {"state_hash": "0" * 16 + "\n"},
        ]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                validate_reply(load_frame(json.dumps({**OBS, **changes})))

    def test_invalid_handshakes(self):
        for prefix in [
            [OBS, WELCOME], [WELCOME, WELCOME], [dict(WELCOME, controller_id=None)],
            [{k: v for k, v in WELCOME.items() if k != "client_id"}],
        ]:
            with self.subTest(prefix=prefix), self.assertRaises((RuntimeError, ValueError)):
                self.client(*prefix, OBS).hello(role="controller", stream=True)

    def run_command(self, *frames, request=None):
        client = self.client(WELCOME, OBS, *frames)
        client.hello(role="controller", stream=True)
        return apply_and_observe(client, request or command(2, []), lambda m: True)

    def test_skip_and_order(self):
        later = dict(NEXT, seq=NEXT["seq"] + 1, logical_step=STEP + 1, state_hash="a" * 16)
        for frames in [(NEXT, ACK), (ACK, NEXT), (later, ACK), (ACK, later)]:
            self.run_command(*frames)
        wrong = dict(NEXT, state_hash="0" * 16)
        for frames in [(wrong, later, ACK), (ACK, wrong), (dict(ACK, before=example("ack")["before"]), NEXT)]:
            with self.subTest(frames=frames), self.assertRaises((RuntimeError, ValueError)):
                self.run_command(*frames)

    def test_superseded_observation_before_ack(self):
        newer = dict(NEXT, seq=NEXT["seq"] + 1, logical_step=STEP + 1, playable=False)
        client = self.client(WELCOME, OBS, NEXT, newer, ACK)
        client.hello(role="controller", stream=True)
        with self.assertRaisesRegex(RuntimeError, "closed the connection"):
            apply_and_observe(client, command(2, []), lambda obs: obs["playable"])

    def test_before_matches_guard(self):
        pose = dict(episode_id=1, active_id=2, active=dict(kind="t", rotation="north", x=3, y=4))
        guard = dict(episode_id=1, active_id=2, x=3, rotation="north", y_range=dict(min=4, max=5))
        req = dict(command(2, []), include_before=True, precondition=guard)
        for y in (4, 5):
            self.run_command(dict(ACK, before=dict(pose, active=dict(pose["active"], y=y))), NEXT, request=req)
        for changes in [{"y": 3}, {"y": 6}, {"x": 2}, {"rotation": "east"}]:
            bad = dict(pose, active={**pose["active"], **changes})
            with self.subTest(changes=changes), self.assertRaises((RuntimeError, ValueError)):
                self.run_command(dict(ACK, before=bad), NEXT, request=req)
        with self.assertRaises((RuntimeError, ValueError)):
            self.run_command(ACK, NEXT, request=req)


if __name__ == "__main__":
    unittest.main()
