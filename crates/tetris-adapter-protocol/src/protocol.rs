//! Protocol module - JSON message types for AI adapter
//!
//! Implements the protocol defined in `protocol/adapter/SPEC.md`.
//! All messages have: type, seq (sequence number), ts (timestamp in ms)

use serde::{Deserialize, Serialize};

use arrayvec::ArrayVec;

/// Protocol version implemented by both the adapter server and bundled clients.
pub const PROTOCOL_VERSION: &str = "3.6.0";

mod version;
pub use version::is_compatible_protocol_version;
mod inbound;
pub use inbound::*;

// ============== Game -> Client Messages ==============

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WelcomeType {
    #[serde(rename = "welcome")]
    Welcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AckType {
    #[serde(rename = "ack")]
    Ack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AckStatus {
    #[serde(rename = "ok")]
    Ok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorType {
    #[serde(rename = "error")]
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorCode {
    #[serde(rename = "handshake_required")]
    HandshakeRequired,
    #[serde(rename = "protocol_mismatch")]
    ProtocolMismatch,
    #[serde(rename = "not_controller")]
    NotController,
    #[serde(rename = "controller_active")]
    ControllerActive,
    #[serde(rename = "invalid_command")]
    InvalidCommand,
    #[serde(rename = "precondition_failed")]
    PreconditionFailed,
    #[serde(rename = "invalid_place")]
    InvalidPlace,
    #[serde(rename = "hold_unavailable")]
    HoldUnavailable,
    #[serde(rename = "snapshot_required")]
    SnapshotRequired,
    #[serde(rename = "backpressure")]
    Backpressure,
}

/// Welcome message (response to hello)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WelcomeMessage {
    #[serde(rename = "type")]
    pub msg_type: WelcomeType,
    pub seq: u64,
    pub ts: u64,
    pub protocol_version: String,
    /// Implementation-defined stable identifier of the authoritative ruleset
    /// and its version.
    ///
    /// A ruleset change may leave `protocol_version` unchanged, so clients
    /// pinned to gameplay semantics MUST compare this value.
    pub ruleset_id: String,
    /// Stable per connection; unique among concurrently connected clients.
    pub client_id: u64,
    /// Assigned role for this connection.
    pub role: AssignedRole,
    /// Currently active controller id; MUST be `null` if no controller exists.
    pub controller_id: Option<u64>,
    pub game_id: String,
    pub capabilities: ServerCapabilities,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerCapabilities {
    #[serde(default)]
    pub action_precondition: bool,
    #[serde(default)]
    pub action_y_range: bool,
    #[serde(default)]
    pub include_before: bool,
    pub formats: [CapabilityFormat; 1],
    #[serde(rename = "command_modes")]
    pub command_modes: [CapabilityCommandMode; 2],

    /// Feature flags (legacy): union of always-present and optional features.
    pub features: Vec<CapabilityFeature>,

    /// Features that are guaranteed to be present in every observation payload.
    pub features_always: Vec<CapabilityFeature>,

    /// Features that may be omitted when unknown/not-applicable.
    pub features_optional: Vec<CapabilityFeature>,

    /// Deterministic controller lifecycle policy.
    pub control_policy: ControlPolicy,
}

impl ServerCapabilities {
    pub fn has_consistent_features(&self) -> bool {
        let members = || self.features_always.iter().chain(&self.features_optional);
        members().all(|f| self.features.contains(f))
            && self.features.iter().all(|f| members().any(|x| x == f))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ControlPolicy {
    pub auto_promote_on_disconnect: bool,
    pub promotion_order: ControlPromotionOrder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ControlPromotionOrder {
    #[serde(rename = "lowest_client_id")]
    LowestClientId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CapabilityFormat {
    #[serde(rename = "json")]
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CapabilityCommandMode {
    #[serde(rename = "action")]
    Action,
    #[serde(rename = "place")]
    Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CapabilityFeature {
    #[serde(rename = "hold")]
    Hold,
    #[serde(rename = "next")]
    Next,
    #[serde(rename = "next_queue")]
    NextQueue,
    #[serde(rename = "can_hold")]
    CanHold,
    #[serde(rename = "ghost_y")]
    GhostY,
    #[serde(rename = "board_id")]
    BoardId,
    #[serde(rename = "events")]
    Events,
    #[serde(rename = "logical_step")]
    LogicalStep,
    #[serde(rename = "state_hash")]
    StateHash,
    #[serde(rename = "score")]
    Score,
    #[serde(rename = "timers")]
    Timers,
    #[serde(rename = "combo")]
    Combo,
    #[serde(rename = "back_to_back")]
    BackToBack,
}

/// Acknowledgment for command receipt
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AckMessage {
    #[serde(rename = "type")]
    pub msg_type: AckType,
    pub seq: u64,
    pub ts: u64,
    pub status: AckStatus,
    #[serde(rename = "correlation_seq")]
    pub correlation_seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_step: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_hash: Option<StateHash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<BeforeSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeforeSnapshot {
    pub episode_id: u32,
    pub active_id: u32,
    pub active: Option<ActivePieceSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardReason {
    IdentityExhausted,
    EpisodeMismatch,
    NoActive,
    ActiveIdMismatch,
    XMismatch,
    RotationMismatch,
    YMismatch,
}

/// Error message
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorMessage {
    #[serde(rename = "type")]
    pub msg_type: ErrorType,
    pub seq: u64,
    pub ts: u64,
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_step: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<GuardReason>,
}

mod observation;
pub use observation::*;

/// Build a hello for this protocol.
pub fn create_hello(seq: u64, client_name: &str, protocol_version: &str) -> HelloMessage {
    HelloMessage {
        msg_type: HelloType::Hello,
        seq,
        ts: current_timestamp_ms(),
        client: ClientInfo {
            name: client_name.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
        protocol_version: protocol_version.to_string(),
        formats: FormatsList { json: true },
        requested: RequestedCapabilities {
            stream_observations: true,
            command_mode: CommandMode::Action,
            role: Some(RequestedRole::Auto),
        },
    }
}

/// Create a welcome message
pub fn create_welcome(
    seq: u64,
    protocol_version: &str,
    ruleset_id: &str,
    client_id: u64,
    role: AssignedRole,
    controller_id: Option<u64>,
) -> WelcomeMessage {
    WelcomeMessage {
        msg_type: WelcomeType::Welcome,
        seq,
        ts: current_timestamp_ms(),
        protocol_version: protocol_version.to_string(),
        ruleset_id: ruleset_id.to_string(),
        client_id,
        role,
        controller_id,
        game_id: "tui-tetris".to_string(),
        capabilities: ServerCapabilities {
            action_precondition: true,
            action_y_range: true,
            include_before: true,
            formats: [CapabilityFormat::Json],
            command_modes: [CapabilityCommandMode::Action, CapabilityCommandMode::Place],
            features: vec![
                CapabilityFeature::Hold,
                CapabilityFeature::Next,
                CapabilityFeature::NextQueue,
                CapabilityFeature::CanHold,
                CapabilityFeature::GhostY,
                CapabilityFeature::BoardId,
                CapabilityFeature::Events,
                CapabilityFeature::LogicalStep,
                CapabilityFeature::StateHash,
                CapabilityFeature::Score,
                CapabilityFeature::Timers,
                CapabilityFeature::Combo,
                CapabilityFeature::BackToBack,
            ],
            features_always: vec![
                CapabilityFeature::Next,
                CapabilityFeature::NextQueue,
                CapabilityFeature::CanHold,
                CapabilityFeature::BoardId,
                CapabilityFeature::Events,
                CapabilityFeature::LogicalStep,
                CapabilityFeature::StateHash,
                CapabilityFeature::Score,
                CapabilityFeature::Timers,
                CapabilityFeature::Combo,
                CapabilityFeature::BackToBack,
            ],
            features_optional: vec![CapabilityFeature::Hold, CapabilityFeature::GhostY],
            control_policy: ControlPolicy {
                auto_promote_on_disconnect: true,
                promotion_order: ControlPromotionOrder::LowestClientId,
            },
        },
    }
}

/// Create an acknowledgment
pub fn create_ack(seq: u64, correlation_seq: u64) -> AckMessage {
    AckMessage {
        msg_type: AckType::Ack,
        before: None,
        seq,
        ts: current_timestamp_ms(),
        status: AckStatus::Ok,
        correlation_seq,
        applied_step: None,
        state_hash: None,
    }
}

/// Create an acknowledgment bound to the state produced by a game command.
pub fn create_applied_ack(
    seq: u64,
    correlation_seq: u64,
    applied_step: u64,
    state_hash: StateHash,
) -> AckMessage {
    AckMessage {
        msg_type: AckType::Ack,
        before: None,
        seq,
        ts: current_timestamp_ms(),
        status: AckStatus::Ok,
        correlation_seq,
        applied_step: Some(applied_step),
        state_hash: Some(state_hash),
    }
}

/// Create an error message
pub fn create_error(seq: u64, code: ErrorCode, message: &str) -> ErrorMessage {
    ErrorMessage {
        msg_type: ErrorType::Error,
        seq,
        ts: current_timestamp_ms(),
        code,
        message: message.to_string(),
        retry_after_ms: None,
        decision_step: None,
        reason: None,
    }
}

pub fn create_backpressure_error(seq: u64, message: &str, retry_after_ms: u64) -> ErrorMessage {
    ErrorMessage {
        msg_type: ErrorType::Error,
        seq,
        ts: current_timestamp_ms(),
        code: ErrorCode::Backpressure,
        message: message.to_string(),
        retry_after_ms: Some(retry_after_ms.max(1)),
        decision_step: None,
        reason: None,
    }
}

/// Get current timestamp in milliseconds
fn current_timestamp_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_version_matches_adapter_spec() {
        assert_eq!(PROTOCOL_VERSION, "3.6.0");
    }
    use tetris_core::types::CoreLastEvent;

    #[test]
    fn test_parse_hello() {
        let json = r#"{"type":"hello","seq":1,"ts":1234567890,"client":{"name":"test-ai","version":"1.0.0"},"protocol_version":"3.0.0","formats":["json"],"requested":{"stream_observations":true,"command_mode":"action"}}"#;

        let result = parse_message(json).unwrap();
        match result {
            ParsedMessage::Hello(msg) => {
                assert_eq!(msg.msg_type, HelloType::Hello);
                assert_eq!(msg.seq, 1);
                assert_eq!(msg.client.name, "test-ai");
                assert_eq!(msg.protocol_version, "3.0.0");
            }
            _ => panic!("Expected Hello message"),
        }
    }

    #[test]
    fn test_parse_command_action() {
        let json = r#"{"type":"command","seq":2,"ts":1234567900,"mode":"action","actions":["moveLeft","rotateCw","hardDrop"]}"#;

        let result = parse_message(json).unwrap();
        match result {
            ParsedMessage::Command {
                command: CommandMessage::Action { actions: a, .. },
                ..
            } => {
                assert_eq!(a.0.len(), 3);
                assert_eq!(a.0[0], ActionName::MoveLeft);
                assert_eq!(a.0[1], ActionName::RotateCw);
                assert_eq!(a.0[2], ActionName::HardDrop);
            }
            _ => panic!("Expected Command message"),
        }
    }

    #[test]
    fn test_parse_control() {
        let json = r#"{"type":"control","seq":3,"ts":1234567910,"action":"claim"}"#;

        let result = parse_message(json).unwrap();
        match result {
            ParsedMessage::Control(msg) => {
                assert_eq!(msg.action, ControlAction::Claim);
            }
            _ => panic!("Expected Control message"),
        }
    }

    #[test]
    fn test_create_welcome() {
        let welcome = create_welcome(
            1,
            PROTOCOL_VERSION,
            "guideline-ds-1.1.0",
            7,
            AssignedRole::Controller,
            Some(7),
        );
        assert_eq!(welcome.msg_type, WelcomeType::Welcome);
        assert_eq!(welcome.seq, 1);
        assert_eq!(welcome.protocol_version, PROTOCOL_VERSION);
        assert_eq!(welcome.ruleset_id, "guideline-ds-1.1.0");
        assert_eq!(welcome.client_id, 7);
        assert_eq!(welcome.role, AssignedRole::Controller);
        assert_eq!(welcome.controller_id, Some(7));
        assert_eq!(welcome.game_id, "tui-tetris");
        assert_eq!(
            welcome.capabilities.control_policy.promotion_order,
            ControlPromotionOrder::LowestClientId
        );
        assert!(
            welcome
                .capabilities
                .control_policy
                .auto_promote_on_disconnect
        );
        assert!(
            welcome
                .capabilities
                .features_always
                .contains(&CapabilityFeature::Events)
        );
        assert!(
            welcome
                .capabilities
                .features_always
                .contains(&CapabilityFeature::LogicalStep)
        );
        assert_eq!(welcome.capabilities.features.len(), 13);
        assert!(
            welcome
                .capabilities
                .features_always
                .contains(&CapabilityFeature::Combo)
        );
        assert!(
            welcome
                .capabilities
                .features_always
                .contains(&CapabilityFeature::BackToBack)
        );
        let mut unique = welcome.capabilities.features.clone();
        unique.sort_by_key(|feature| format!("{feature:?}"));
        unique.dedup();
        assert_eq!(unique.len(), welcome.capabilities.features.len());
    }

    #[test]
    fn test_create_error() {
        let error = create_error(
            5,
            ErrorCode::NotController,
            "Only controller may send commands",
        );
        assert_eq!(error.msg_type, ErrorType::Error);
        assert_eq!(error.code, ErrorCode::NotController);
        assert_eq!(error.retry_after_ms, None);
    }

    #[test]
    fn test_serde_roundtrip() {
        let ack = create_ack(10, 5);
        let json = serde_json::to_string(&ack).unwrap();
        let parsed: AckMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.seq, ack.seq);
        assert_eq!(parsed.status, ack.status);
    }

    #[test]
    fn transition_event_from_core_event_maps_tspin_and_combo() {
        let ev = CoreLastEvent {
            locked: true,
            lines_cleared: 2,
            line_clear_score: 1200,
            tspin: Some(tetris_core::types::TSpinKind::Full),
            combo: 1,
            back_to_back: true,
        };

        let mapped = TransitionEvent::from(ev);
        assert!(mapped.locked);
        assert_eq!(mapped.lines_cleared, 2);
        assert_eq!(mapped.line_clear_score, 1200);
        assert_eq!(mapped.tspin, Some(TSpinLower::Full));
        assert_eq!(mapped.combo, 1);
        assert!(mapped.back_to_back);

        let ev = CoreLastEvent {
            locked: true,
            lines_cleared: 1,
            line_clear_score: 200,
            tspin: Some(tetris_core::types::TSpinKind::Mini),
            combo: 0,
            back_to_back: false,
        };
        let mapped = TransitionEvent::from(ev);
        assert_eq!(mapped.tspin, Some(TSpinLower::Mini));
        assert_eq!(mapped.combo, 0);
        assert!(!mapped.back_to_back);
    }
}
