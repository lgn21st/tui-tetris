# /// script
# dependencies = ["jsonschema>=4.18,<5"]
# ///
"""Replay short server traces against the real online client, without a game clock."""
import io
import json
import unittest
from pathlib import Path
from unittest.mock import patch

from adapter_verify import verify_determinism, AdapterClient, apply_and_observe, command, load_frame, validate_reply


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

    def test_command_must_follow_completed_steps(self):
        for step in [STEP - 2, STEP - 1]:
            with self.subTest(step=step), self.assertRaisesRegex(ValueError, "completed"):
                self.run_command(dict(ACK, applied_step=step), NEXT)
        for result in [dict(ACK, seq=3, correlation_seq=3),
                       dict(example("error"), seq=3, decision_step=STEP)]:
            client = self.client(WELCOME, OBS, ACK, result)
            client.hello(role="controller", stream=True)
            client.send(command(2, []))
            client.read()
            client.send(dict(command(3, []), precondition=dict(episode_id=1, active_id=1)))
            with self.subTest(result=result), self.assertRaisesRegex(ValueError, "completed"):
                client.read()

    def test_probe_requires_control_before_game_commands(self):
        client = self.client(dict(WELCOME, role="observer", controller_id=99), OBS)
        with self.assertRaisesRegex(RuntimeError, "controller"):
            client.hello(role="controller", stream=True)
        self.assertEqual(client.sock.sendall.call_count, 1)

    def test_auto_uses_assigned_role(self):
        for welcome in [WELCOME, dict(WELCOME, role="observer", controller_id=99)]:
            with self.subTest(role=welcome["role"]):
                client = self.client(welcome)
                client.hello(role="auto", stream=False)
                if welcome["role"] == "controller":
                    client.send(command(2, []))
                else:
                    with self.assertRaisesRegex(RuntimeError, "controller"):
                        client.send(command(2, []))

    def test_observer_cannot_send_game_commands(self):
        client = self.client(dict(WELCOME, role="observer", controller_id=None), OBS)
        client.hello(role="observer", stream=True)
        with self.assertRaisesRegex(RuntimeError, "controller"):
            client.send(command(2, []))
        self.assertEqual(client.sock.sendall.call_count, 1)

    def test_control_ack_updates_authority(self):
        ack = dict(type="ack", seq=2, ts=1, status="ok", correlation_seq=2)
        client = self.client(WELCOME, ack, dict(ack, seq=3, correlation_seq=3))
        client.hello(role="controller", stream=False)
        client.send(dict(type="control", seq=2, ts=1, action="release"))
        client.read()
        with self.assertRaisesRegex(RuntimeError, "controller"):
            client.send(command(3, []))
        client.send(dict(type="control", seq=3, ts=1, action="claim"))
        client.read()
        client.send(command(4, []))

    def test_guard_rejection_releases_superseded_hashes(self):
        later = dict(NEXT, seq=NEXT["seq"] + 1, logical_step=STEP + 1)
        rejection = dict(example("error"), seq=2, decision_step=STEP)
        client = self.client(WELCOME, OBS, NEXT, later, rejection)
        client.hello(role="controller", stream=True)
        client.send(dict(command(2, []), precondition=dict(episode_id=1, active_id=1)))
        for _ in range(3):
            client.read()
        self.assertEqual(client.hashes, {STEP + 1: later["state_hash"]})

    def test_incomparable_checkpoint_runs(self):
        with patch("adapter_verify.collect_signature", side_effect=[("a", []), ("b", [])]):
            with self.assertRaisesRegex(RuntimeError, "ruleset"):
                verify_determinism(unittest.mock.Mock())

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
