use super::{ArrayVec, Deserialize, RotationLower, Serialize};
// Serde also accepts externally tagged objects for unit variants. Wire
// discriminants must be strings, including JSON-escaped spellings.
pub(super) fn string_enum<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    struct Name<T>(std::marker::PhantomData<T>);
    impl<'de, T: serde::de::DeserializeOwned> serde::de::Visitor<'de> for Name<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a string enum name")
        }
        fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<T, E> {
            T::deserialize(serde::de::value::StrDeserializer::new(name))
        }
    }
    d.deserialize_str(Name(std::marker::PhantomData))
}

// ============== Client -> Game Messages ==============

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HelloType {
    #[serde(rename = "hello")]
    #[default]
    Hello,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ControlType {
    #[serde(rename = "control")]
    #[default]
    Control,
}

/// Client hello message (first message to establish connection)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelloMessage {
    #[serde(rename = "type")]
    #[serde(deserialize_with = "string_enum")]
    pub msg_type: HelloType,
    pub seq: u64,
    pub ts: u64,
    #[serde(deserialize_with = "object")]
    pub client: ClientInfo,
    pub protocol_version: String,
    pub formats: FormatsList,
    #[serde(deserialize_with = "object")]
    pub requested: RequestedCapabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatsList {
    pub json: bool,
}

impl<'de> Deserialize<'de> for FormatsList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = FormatsList;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, "an array of format strings")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut json = false;
                while let Some(v) = seq.next_element::<String>()? {
                    if v == "json" {
                        json = true;
                    }
                }
                Ok(FormatsList { json })
            }
        }

        deserializer.deserialize_seq(V)
    }
}

impl Serialize for FormatsList {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(if self.json { 1 } else { 0 }))?;
        if self.json {
            seq.serialize_element("json")?;
        }
        seq.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestedCapabilities {
    #[serde(rename = "stream_observations")]
    pub stream_observations: bool,
    #[serde(rename = "command_mode")]
    #[serde(deserialize_with = "string_enum")]
    pub command_mode: CommandMode,
    /// Optional role request for deterministic controller/observer negotiation.
    /// Per spec, this MUST NOT change role unless explicitly supported by the adapter.
    #[serde(
        default,
        deserialize_with = "requested_role",
        skip_serializing_if = "Option::is_none"
    )]
    pub role: Option<RequestedRole>,
}

fn requested_role<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<RequestedRole>, D::Error> {
    string_enum(d).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestedRole {
    Auto,
    Controller,
    Observer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AssignedRole {
    #[serde(rename = "controller")]
    Controller,
    #[serde(rename = "observer")]
    Observer,
}

/// Only validated, mutually exclusive commands leave the decoder.
#[derive(Debug, Clone)]
pub enum CommandMessage {
    Action {
        actions: ActionList,
        restart: Option<RestartCommand>,
        precondition: Option<ActionGuard>,
        include_before: bool,
    },
    Place {
        place: PlaceCommand,
    },
}

// Deserialize the flat JSON object directly. Nested internally tagged enums
// require Serde to buffer every field before it can dispatch on type and mode.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandFields {
    #[serde(rename = "type")]
    #[serde(deserialize_with = "string_enum")]
    _kind: CommandTag,
    seq: u64,
    ts: u64,
    #[serde(deserialize_with = "string_enum")]
    mode: CommandMode,
    #[serde(default, deserialize_with = "present")]
    actions: Option<ActionList>,
    #[serde(default, deserialize_with = "optional_object")]
    restart: Option<RestartCommand>,
    #[serde(default, deserialize_with = "optional_object")]
    place: Option<PlaceCommand>,
    #[serde(default, deserialize_with = "optional_object")]
    precondition: Option<ActionGuard>,
    #[serde(default, deserialize_with = "present")]
    include_before: Option<bool>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct GuardFields {
    episode_id: u32,
    active_id: u32,
    #[serde(default, deserialize_with = "present")]
    x: Option<i8>,
    #[serde(default, deserialize_with = "present")]
    y: Option<i8>,
    #[serde(default, deserialize_with = "optional_object")]
    y_range: Option<HeightRange>,
    #[serde(default, deserialize_with = "guard_rotation")]
    rotation: Option<RotationLower>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeightRange {
    min: i8,
    max: i8,
}

/// Exact rows and closed ranges have a single representation after decoding.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(try_from = "GuardFields")]
pub struct ActionGuard {
    pub episode_id: u32,
    pub active_id: u32,
    pub x: Option<i8>,
    y: Option<(i8, i8)>,
    pub rotation: Option<RotationLower>,
}

impl ActionGuard {
    pub fn height(self) -> Option<(i8, i8)> {
        self.y
    }
}

impl TryFrom<GuardFields> for ActionGuard {
    type Error = &'static str;

    fn try_from(fields: GuardFields) -> Result<Self, Self::Error> {
        let y = match (fields.y, fields.y_range) {
            (None, None) => None,
            (Some(y), None) => Some((y, y)),
            (None, Some(r)) if r.min <= r.max => Some((r.min, r.max)),
            _ => return Err("expected one ordered height interval"),
        };
        Ok(Self {
            episode_id: fields.episode_id,
            active_id: fields.active_id,
            x: fields.x,
            rotation: fields.rotation,
            y,
        })
    }
}

fn guard_rotation<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<RotationLower>, D::Error> {
    string_enum(d).map(Some)
}

#[derive(Deserialize)]
enum CommandTag {
    #[serde(rename = "command")]
    Command,
}

// Serde structs also accept positional sequences. The wire format only
// permits objects here. Delegate field decoding without building a JSON tree.
pub(super) fn object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<T, D::Error> {
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Object(std::marker::PhantomData))
}

pub(super) fn optional_object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    object(d).map(Some)
}

/// An omitted field is optional. A present field cannot be null.
pub(super) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartCommand {
    pub seed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandMode {
    Action,
    Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionName {
    MoveLeft,
    MoveRight,
    SoftDrop,
    HardDrop,
    RotateCw,
    RotateCcw,
    Hold,
    Pause,
    Restart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionList(pub ArrayVec<ActionName, 32>);

impl<'de> Deserialize<'de> for ActionList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ActionList;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, "an array of action strings")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut out = ArrayVec::<ActionName, 32>::new();
                #[derive(Deserialize)]
                #[serde(transparent)]
                struct Action(#[serde(deserialize_with = "string_enum")] ActionName);
                while let Some(Action(a)) = seq.next_element::<Action>()? {
                    out.try_push(a)
                        .map_err(|_| serde::de::Error::custom("too many actions"))?;
                }
                Ok(ActionList(out))
            }
        }

        deserializer.deserialize_seq(V)
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(from = "PlaceFields")]
pub struct PlaceCommand {
    pub x: i8,
    pub rotation: RotationLower,
    pub use_hold: bool,
}

impl From<PlaceFields> for PlaceCommand {
    fn from(fields: PlaceFields) -> Self {
        Self {
            x: fields.x,
            rotation: fields.rotation,
            use_hold: fields.use_hold,
        }
    }
}

#[derive(Deserialize)]
struct PlaceFields {
    x: i8,
    #[serde(deserialize_with = "string_enum")]
    rotation: RotationLower,
    #[serde(rename = "useHold")]
    use_hold: bool,
    // Reject misplaced execution parameters, while preserving unrelated extensions.
    #[serde(
        default,
        rename = "precondition",
        alias = "include_before",
        alias = "actions",
        alias = "restart",
        alias = "use_hold",
        deserialize_with = "misplaced_parameter"
    )]
    _reserved: (),
}

fn misplaced_parameter<'de, D: serde::Deserializer<'de>>(_: D) -> Result<(), D::Error> {
    Err(serde::de::Error::custom("misplaced place parameter"))
}

/// Control message (claim/release controller status)
#[derive(Debug, Clone, Deserialize)]
pub struct ControlMessage {
    #[serde(rename = "type")]
    #[serde(deserialize_with = "string_enum")]
    pub msg_type: ControlType,
    pub seq: u64,
    pub ts: u64,
    #[serde(deserialize_with = "string_enum")]
    pub action: ControlAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlAction {
    Claim,
    Release,
}

#[derive(Debug, Clone)]
pub enum ParsedMessage {
    Hello(HelloMessage),
    Command {
        seq: u64,
        ts: u64,
        command: CommandMessage,
    },
    Control(ControlMessage),
}

#[derive(Debug, Deserialize, Copy, Clone)]
pub struct Envelope {
    #[serde(rename = "type")]
    #[serde(deserialize_with = "string_enum")]
    pub kind: MessageKind,
    pub seq: u64,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Copy, Clone)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    Hello,
    Command,
    Control,
    #[serde(other)]
    Unknown,
}

#[derive(Debug)]
pub struct InvalidMessage {
    pub envelope: Option<Envelope>,
    pub code: super::ErrorCode,
}

impl ParsedMessage {
    pub fn envelope(&self) -> Envelope {
        match self {
            Self::Hello(m) => Envelope {
                kind: MessageKind::Hello,
                seq: m.seq,
            },
            Self::Control(m) => Envelope {
                kind: MessageKind::Control,
                seq: m.seq,
            },
            Self::Command { seq, .. } => Envelope {
                kind: MessageKind::Command,
                seq: *seq,
            },
        }
    }
}

/// Decode frequent command frames in a single pass. Recover the envelope
/// structurally for rejected commands, including invalid action names.
pub fn parse_message(json: &str) -> Result<ParsedMessage, InvalidMessage> {
    use super::ErrorCode::{InvalidCommand, InvalidPlace};
    let invalid = |envelope| InvalidMessage {
        envelope,
        code: InvalidCommand,
    };
    if !json.trim_start().starts_with('{') {
        return Err(invalid(None));
    }
    if let Ok(f) = serde_json::from_str::<CommandFields>(json) {
        let command = match (f.mode, f.actions, f.restart, f.place) {
            (CommandMode::Action, Some(actions), restart, None)
                if restart.is_none() || actions.0.contains(&ActionName::Restart) =>
            {
                CommandMessage::Action {
                    actions,
                    restart,
                    precondition: f.precondition,
                    include_before: f.include_before.unwrap_or(false),
                }
            }
            (CommandMode::Place, None, None, Some(place))
                if f.precondition.is_none() && f.include_before.is_none() =>
            {
                CommandMessage::Place { place }
            }
            _ => {
                return Err(invalid(Some(Envelope {
                    kind: MessageKind::Command,
                    seq: f.seq,
                })));
            }
        };
        return Ok(ParsedMessage::Command {
            seq: f.seq,
            ts: f.ts,
            command,
        });
    }
    let envelope: Envelope = serde_json::from_str(json).map_err(|_| invalid(None))?;
    let mut err = invalid(Some(envelope));
    match envelope.kind {
        MessageKind::Hello => serde_json::from_str(json)
            .map(ParsedMessage::Hello)
            .map_err(|_| err),
        MessageKind::Control => serde_json::from_str(json)
            .map(ParsedMessage::Control)
            .map_err(|_| err),
        MessageKind::Command => {
            // Preserve the existing invalid_place response for bad rotation names.
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(json)
                && v["mode"] == "place"
                && v["place"]["rotation"].is_string()
                && RotationLower::deserialize(&v["place"]["rotation"]).is_err()
            {
                err.code = InvalidPlace;
            }
            Err(err)
        }
        MessageKind::Unknown => Err(err),
    }
}
