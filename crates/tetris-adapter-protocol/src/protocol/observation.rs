//! Observation wire types and deterministic conversions.
use arrayvec::ArrayVec;
use serde::{Deserialize, Serialize};
use tetris_core::types::{CoreLastEvent, PieceKind, Rotation, TSpinKind};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ObservationType {
    #[serde(rename = "observation")]
    Observation,
}

/// Game state observation (sent to all clients)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservationMessage {
    #[serde(rename = "type")]
    pub msg_type: ObservationType,
    pub seq: u64,
    pub ts: u64,
    #[serde(rename = "logical_step")]
    pub logical_step: u64,
    pub playable: bool,
    pub paused: bool,
    #[serde(rename = "game_over")]
    pub game_over: bool,
    #[serde(rename = "episode_id")]
    pub episode_id: u32,
    pub seed: u32,
    #[serde(rename = "piece_id")]
    pub piece_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_id: Option<u32>,
    #[serde(rename = "step_in_piece")]
    pub step_in_piece: u32,
    pub board: BoardSnapshot,
    #[serde(rename = "board_id")]
    pub board_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<ActivePieceSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "ghost_y")]
    pub ghost_y: Option<i8>,
    pub next: PieceKindLower, // Single next piece (for compatibility)
    #[serde(rename = "next_queue")]
    pub next_queue: [PieceKindLower; 5], // Full next queue
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<PieceKindLower>,
    #[serde(rename = "can_hold")]
    pub can_hold: bool,
    pub events: EventList,
    #[serde(rename = "state_hash")]
    pub state_hash: StateHash,
    pub score: u32,
    pub level: u32,
    pub lines: u32,
    /// Current combo index. `-1` means no active chain.
    pub combo: i32,
    pub back_to_back: bool,
    pub timers: TimersSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardSnapshot {
    pub width: u8,
    pub height: u8,
    pub cells: [[u8; 10]; 20], // 0 = empty, 1-7 = piece kind
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActivePieceSnapshot {
    pub kind: PieceKindLower,
    pub rotation: RotationLower,
    pub x: i8,
    pub y: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PieceKindLower {
    #[serde(rename = "i")]
    I,
    #[serde(rename = "o")]
    O,
    #[serde(rename = "t")]
    T,
    #[serde(rename = "s")]
    S,
    #[serde(rename = "z")]
    Z,
    #[serde(rename = "j")]
    J,
    #[serde(rename = "l")]
    L,
}

impl From<PieceKind> for PieceKindLower {
    fn from(value: PieceKind) -> Self {
        match value {
            PieceKind::I => Self::I,
            PieceKind::O => Self::O,
            PieceKind::T => Self::T,
            PieceKind::S => Self::S,
            PieceKind::Z => Self::Z,
            PieceKind::J => Self::J,
            PieceKind::L => Self::L,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RotationLower {
    #[serde(rename = "north")]
    North,
    #[serde(rename = "east")]
    East,
    #[serde(rename = "south")]
    South,
    #[serde(rename = "west")]
    West,
}

impl From<tetris_core::core::ActiveSnapshot> for ActivePieceSnapshot {
    fn from(piece: tetris_core::core::ActiveSnapshot) -> Self {
        Self {
            kind: piece.kind.into(),
            rotation: piece.rotation.into(),
            x: piece.x,
            y: piece.y,
        }
    }
}

impl From<Rotation> for RotationLower {
    fn from(value: Rotation) -> Self {
        match value {
            Rotation::North => Self::North,
            Rotation::East => Self::East,
            Rotation::South => Self::South,
            Rotation::West => Self::West,
        }
    }
}

impl From<RotationLower> for Rotation {
    fn from(value: RotationLower) -> Self {
        match value {
            RotationLower::North => Rotation::North,
            RotationLower::East => Rotation::East,
            RotationLower::South => Rotation::South,
            RotationLower::West => Rotation::West,
        }
    }
}

/// Deterministic state hash serialized as lowercase hex (without heap allocation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateHash(pub u64);

impl Serialize for StateHash {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut buf = [0u8; 16];
        let mut v = self.0;
        for i in 0..16 {
            let nib = (v & 0x0f) as usize;
            buf[15 - i] = HEX[nib];
            v >>= 4;
        }
        let s = std::str::from_utf8(&buf).expect("hex is valid utf8");
        serializer.serialize_str(s)
    }
}

impl<'de> Deserialize<'de> for StateHash {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = <&str>::deserialize(deserializer)?;
        if s.len() != 16 {
            return Err(serde::de::Error::custom("expected 16 hex digits"));
        }
        let mut v: u64 = 0;
        for b in s.as_bytes() {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u64,
                b'a'..=b'f' => (b - b'a' + 10) as u64,
                _ => return Err(serde::de::Error::custom("invalid hex")),
            };
            v = (v << 4) | d;
        }
        Ok(StateHash(v))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionEvent {
    pub locked: bool,
    #[serde(rename = "lines_cleared")]
    pub lines_cleared: u32,
    #[serde(rename = "line_clear_score")]
    pub line_clear_score: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tspin: Option<TSpinLower>,
    pub combo: i32,
    #[serde(rename = "back_to_back")]
    pub back_to_back: bool,
}

/// Bounded events emitted by one authoritative transition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventList(pub ArrayVec<TransitionEvent, 4>);

impl Serialize for EventList {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for event in &self.0 {
            seq.serialize_element(event)?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for EventList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = EventList;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("at most four transition events")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut events = ArrayVec::new();
                while let Some(event) = seq.next_element()? {
                    events
                        .try_push(event)
                        .map_err(|_| serde::de::Error::custom("too many transition events"))?;
                }
                Ok(EventList(events))
            }
        }
        deserializer.deserialize_seq(Visitor)
    }
}

impl From<CoreLastEvent> for TransitionEvent {
    fn from(value: CoreLastEvent) -> Self {
        Self {
            locked: value.locked,
            lines_cleared: value.lines_cleared,
            line_clear_score: value.line_clear_score,
            tspin: value.tspin.and_then(|t| match t {
                TSpinKind::Mini => Some(TSpinLower::Mini),
                TSpinKind::Full => Some(TSpinLower::Full),
                TSpinKind::None => None,
            }),
            combo: value.combo,
            back_to_back: value.back_to_back,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TSpinLower {
    #[serde(rename = "mini")]
    Mini,
    #[serde(rename = "full")]
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimersSnapshot {
    #[serde(rename = "drop_ms")]
    pub drop_ms: u32,
    #[serde(rename = "lock_ms")]
    pub lock_ms: u32,
    #[serde(rename = "line_clear_ms")]
    pub line_clear_ms: u32,
}
