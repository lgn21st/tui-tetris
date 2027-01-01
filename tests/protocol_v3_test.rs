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
    assert_eq!(PROTOCOL_VERSION, "3.6.4");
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
    let ack = create_applied_ack(11, 42, StateHash(0xabc));
    let json = serde_json::to_value(ack).unwrap();

    assert_eq!(json["seq"], 11);
    assert_eq!(json["correlation_seq"], 11);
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

#[test]
fn future_guard_reason_preserves_error_and_freshness_bound() {
    use tetris_adapter_protocol::protocol::{ErrorCode, ErrorMessage, GuardReason};
    let message: ErrorMessage = serde_json::from_str(r#"{"type":"error","seq":3,"ts":0,"message":"failed","code":"precondition_failed","decision_step":42,"reason":"future_mismatch"}"#).unwrap();
    assert_eq!(message.code, ErrorCode::PreconditionFailed);
    assert_eq!(message.decision_step, Some(42));
    assert_eq!(message.reason, Some(GuardReason::Unknown));
}

#[test]
fn guard_decoder_normalizes_equivalent_heights() {
    use tetris_adapter_protocol::protocol::{CommandMessage, ParsedMessage, parse_message};
    let decode = |height: &str| {
        let raw = r#"{"type":"command","seq":2,"ts":0,"mode":"action","actions":[],"precondition":{"episode_id":1,"active_id":2,HEIGHT}}"#.replace("HEIGHT",height);
        let ParsedMessage::Command {
            command:
                CommandMessage::Action {
                    precondition: Some(guard),
                    ..
                },
            ..
        } = parse_message(&raw).unwrap()
        else {
            panic!()
        };
        guard.height()
    };
    assert_eq!(decode(r#""y":4"#), decode(r#""y_range":{"min":4,"max":4}"#));
}

#[test]
fn strict_server_replies_and_escaped_hashes() {
    use tetris_adapter_protocol::protocol::{AckMessage, ObservationMessage};
    let ack = r#"{"type":"ack","seq":7,"ts":1,"status":"ok","correlation_seq":7,"applied_step":22,"state_hash":"\u0061bcdef0123456789","before":{"episode_id":1,"active_id":2,"active":null}}"#;
    let parsed: AckMessage = serde_json::from_str(ack).unwrap();
    assert_eq!(parsed.state_hash, Some(StateHash(0xabcdef0123456789)));
    for raw in [
        ack.replace(r#""correlation_seq":7"#, r#""correlation_seq":6"#),
        ack.replace(r#","active":null"#, ""),
        ack.replace(r#""applied_step":22,"#, ""),
        ack.replace("null", r#"["t","north",3,4]"#),
    ] {
        assert!(serde_json::from_str::<AckMessage>(&raw).is_err(), "{raw}");
    }
    let mut game = GameState::new(3);
    game.start();
    let mut obs = serde_json::to_value(build_observation(1, 1, &game.snapshot(), &[])).unwrap();
    obs["state_hash"] = serde_json::json!("abcdef0123456789");
    let escaped = obs.to_string().replace("abcdef01", r#"\u0061bcdef01"#);
    assert!(serde_json::from_str::<ObservationMessage>(&escaped).is_ok());
    for (key, raw) in [
        ("active", r#"["t","north",3,4]"#),
        (
            "active",
            r#"{"kind":{"t":null},"rotation":"north","x":3,"y":4}"#,
        ),
        ("combo", "-2"),
        ("active_id", "null"),
        ("next", r#"{"i":null}"#),
        (
            "events",
            r#"[{"locked":true,"lines_cleared":5,"line_clear_score":0,"combo":0,"back_to_back":false}]"#,
        ),
    ] {
        let mut bad = obs.clone();
        bad[key] = serde_json::from_str(raw).unwrap();
        assert!(
            serde_json::from_str::<ObservationMessage>(&bad.to_string()).is_err(),
            "{key} {raw}"
        );
    }
}

#[test]
fn error_contract_364() {
    use tetris_adapter_protocol::protocol::ErrorMessage;
    for line in include_str!("../protocol/adapter/conformance/errors.jsonl").lines() {
        let case: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(
            serde_json::from_str::<ErrorMessage>(&case["message"].to_string()).is_ok(),
            case["valid"],
            "{line}"
        );
    }
}
