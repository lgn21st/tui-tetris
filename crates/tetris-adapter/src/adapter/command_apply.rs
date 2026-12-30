use super::runtime::ClientCommand;
use arrayvec::ArrayVec;
use tetris_adapter_protocol::protocol::ErrorCode;
use tetris_adapter_protocol::protocol::{ActionList, ActionName, CommandMessage};
use tetris_core::types::GameAction;
use tetris_session::engine::place::PlaceError;
use tetris_session::engine::session::{ActionPrecondition, HeightGuard};

pub fn map_place_error_code(err: PlaceError) -> ErrorCode {
    match err {
        PlaceError::HoldUnavailable => ErrorCode::HoldUnavailable,
        PlaceError::RotationBlocked
        | PlaceError::XOutOfBounds
        | PlaceError::XBlocked
        | PlaceError::NotPlayable
        | PlaceError::NoActive => ErrorCode::InvalidPlace,
    }
}

/// Map a protocol command into an engine command.
pub(super) fn map_command(cmd: &CommandMessage) -> ClientCommand {
    match cmd {
        CommandMessage::Action {
            actions: ActionList(list),
            restart,
            precondition,
            ..
        } => {
            let mut actions = ArrayVec::new();
            for a in list.iter().copied() {
                let ga = match a {
                    ActionName::MoveLeft => GameAction::MoveLeft,
                    ActionName::MoveRight => GameAction::MoveRight,
                    ActionName::SoftDrop => GameAction::SoftDrop,
                    ActionName::HardDrop => GameAction::HardDrop,
                    ActionName::RotateCw => GameAction::RotateCw,
                    ActionName::RotateCcw => GameAction::RotateCcw,
                    ActionName::Hold => GameAction::Hold,
                    ActionName::Pause => GameAction::Pause,
                    ActionName::Restart => GameAction::Restart,
                };
                actions.push(ga);
            }
            ClientCommand::Actions {
                actions,
                precondition: precondition.map(|p| ActionPrecondition {
                    episode_id: p.episode_id,
                    active_id: p.active_id,
                    x: p.x,
                    y: match p.y_range {
                        Some(r) => {
                            Some(HeightGuard::new(r.min, r.max).expect("validated height interval"))
                        }
                        None => p.y.map(HeightGuard::from),
                    },
                    rotation: p.rotation.map(Into::into),
                }),
                restart_seed: restart.as_ref().map(|r| r.seed),
            }
        }
        CommandMessage::Place { place, .. } => ClientCommand::Place {
            x: place.x,
            rotation: place.rotation.into(),
            use_hold: place.use_hold,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_place_error_code_maps_hold_unavailable() {
        assert_eq!(
            map_place_error_code(PlaceError::HoldUnavailable),
            ErrorCode::HoldUnavailable
        );
        assert_eq!(
            map_place_error_code(PlaceError::RotationBlocked),
            ErrorCode::InvalidPlace
        );
    }
}
