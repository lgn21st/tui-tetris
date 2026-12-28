//! Application ordering for one live fixed step.
use std::sync::Arc;
use tetris_adapter::adapter::observation::build_observation;
use tetris_adapter::adapter::observation_schedule::ObservationSchedule;
use tetris_adapter::adapter::replies::PendingReplies;
use tetris_adapter::adapter::{Adapter, InboundCommand, OutboundMessage};
use tetris_core::types::GameAction;
use tetris_session::engine::session::{
    MAX_COMMANDS_PER_STEP, SessionRuntime, StepInput, Transition,
};

pub fn step_session(
    adapter: &mut Option<Adapter>,
    session: &mut SessionRuntime,
    observations: &mut ObservationSchedule,
    local_actions: &[GameAction],
    has_streaming_subscribers: bool,
) -> Transition {
    let inbound = std::iter::from_fn(|| adapter.as_mut()?.try_recv());
    let (transition, broadcast) = advance(
        session,
        observations,
        inbound,
        local_actions,
        has_streaming_subscribers,
    );
    if let (Some(adapter), Some(message)) = (adapter, broadcast) {
        adapter.send(message);
    }
    transition
}

/// Consume at most one step's budget. Snapshot requests see the preceding completed step.
pub fn advance(
    session: &mut SessionRuntime,
    observations: &mut ObservationSchedule,
    inbound: impl Iterator<Item = InboundCommand>,
    local_actions: &[GameAction],
    streaming: bool,
) -> (Transition, Option<OutboundMessage>) {
    let mut replies = PendingReplies::default();
    let mut input = StepInput::default();
    for command in inbound.take(MAX_COMMANDS_PER_STEP) {
        replies.collect(command, session, observations, &mut input);
    }
    input.local.extend(local_actions.iter().copied());
    let transition = session.transition(&input);
    replies.deliver(session, &transition);
    observations.record_step(&transition.events);
    let broadcast = if streaming {
        observations
            .after_tick(session.snapshot())
            .map(|(seq, events)| OutboundMessage::BroadcastObservationArc {
                obs: Arc::new(build_observation(
                    seq,
                    session.logical_step(),
                    session.snapshot(),
                    &events,
                )),
            })
    } else {
        None
    };
    (transition, broadcast)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetris_core::types::GameAction;
    use tetris_session::engine::session::SessionRuntime;

    #[test]
    fn shared_step_advances_session_without_an_adapter() {
        let mut session = SessionRuntime::new(1);
        let mut observations = ObservationSchedule::new(session.snapshot(), 20);
        let mut adapter = None;

        let result = step_session(
            &mut adapter,
            &mut session,
            &mut observations,
            &[GameAction::HardDrop],
            false,
        );

        assert!(result.events.first().expect("lock event").locked);
        assert_eq!(session.snapshot().board_id, session.game().board_id());
        assert_eq!(session.game().step_in_piece(), 1);
    }
}
