use tetris_adapter::adapter::observation::build_observation;
use tetris_adapter_protocol::protocol::{
    PROTOCOL_VERSION, StateHash, TransitionEvent, create_applied_ack,
};
use tetris_core::core::GameState;
use tetris_core::types::{CoreLastEvent, TSpinKind};

fn event(lines: u32) -> TransitionEvent {
    CoreLastEvent {
        locked: true,
        lines_cleared: lines,
        line_clear_score: lines * 100,
        tspin: Some(TSpinKind::Full),
        combo: 1,
        back_to_back: true,
    }
    .into()
}

#[test]
fn v3_observation_exposes_logical_step_and_all_events() {
    assert_eq!(PROTOCOL_VERSION, "3.5.0");
    let mut game = GameState::new(3);
    game.start();
    let observation = build_observation(8, 21, &game.snapshot(), &[event(1), event(2)]);
    let json = serde_json::to_value(observation).unwrap();

    assert_eq!(json["logical_step"], 21);
    assert_eq!(json["events"].as_array().unwrap().len(), 2);
    assert_eq!(json["events"][1]["lines_cleared"], 2);
    assert!(json.get("last_event").is_none());
}

#[test]
fn applied_ack_correlates_command_with_authoritative_state() {
    let ack = create_applied_ack(11, 7, 42, StateHash(0xabc));
    let json = serde_json::to_value(ack).unwrap();

    assert_eq!(json["seq"], 11);
    assert_eq!(json["correlation_seq"], 7);
    assert!(json.get("before").is_none());
    assert_eq!(json["applied_step"], 42);
    assert_eq!(json["state_hash"], "0000000000000abc");
}

#[test]
fn command_contract_vectors() {
    for line in include_str!("../protocol/adapter/conformance/commands.jsonl").lines() {
        let case: serde_json::Value = serde_json::from_str(line).unwrap();
        let msg = case["message"].to_string();
        assert_eq!(
            tetris_adapter_protocol::protocol::parse_message(&msg).is_ok(),
            case["valid"],
            "{msg}"
        );
    }
}

#[test]
fn state_hash_requires_sixteen_lowercase_hex_digits() {
    for hash in [
        "",
        "a",
        "FFFFFFFFFFFFFFFF",
        "0123456789abcdef0",
        " 0123456789abcdef",
    ] {
        assert!(
            serde_json::from_str::<StateHash>(&format!(r#""{hash}""#)).is_err(),
            "{hash}"
        );
    }
}

#[test]
fn integer_wire_literals_are_checked_before_reserialization() {
    for line in include_str!("../protocol/adapter/conformance/integer-frames.tsv").lines() {
        let (expected, raw) = line.split_once('\t').unwrap();
        assert_eq!(
            tetris_adapter_protocol::protocol::parse_message(raw).is_ok(),
            expected == "valid",
            "{raw}"
        );
    }
}

#[test]
fn identical_state_hash_does_not_establish_active_identity() {
    let mut game = GameState::new(3);
    game.start();
    let mut snapshot = game.snapshot();
    let old = build_observation(1, 0, &snapshot, &[]);
    snapshot.active_id += 1;
    let replacement = build_observation(2, 1, &snapshot, &[]);
    assert_eq!(old.state_hash, replacement.state_hash);
    assert_ne!(old.active_id, replacement.active_id);
}
