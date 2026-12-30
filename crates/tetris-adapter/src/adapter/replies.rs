//! Correlate accepted commands with their originating mailboxes.
use super::command_apply::map_place_error_code;
use super::observation::{build_observation, observation_hash};
use super::observation_schedule::ObservationSchedule;
use super::runtime::{ClientResponder, InboundCommand, InboundPayload};
use arrayvec::ArrayVec;
use std::sync::Arc;
use tetris_adapter_protocol::protocol::{
    BeforeSnapshot, ErrorCode, GuardReason, create_applied_ack, create_error,
};
use tetris_session::engine::session::{
    CommandError, GuardFailure, MAX_COMMANDS_PER_STEP, SessionRuntime, StepInput, Transition,
};

impl InboundCommand {
    pub fn reply_snapshot(&self, session: &SessionRuntime, schedule: &mut ObservationSchedule) {
        let (seq, events) = schedule.immediate();
        self.responder.send_observation(Arc::new(build_observation(
            seq,
            session.logical_step(),
            session.snapshot(),
            &events,
        )));
    }
}

#[derive(Default)]
pub struct PendingReplies(ArrayVec<(u64, ClientResponder), MAX_COMMANDS_PER_STEP>);

impl PendingReplies {
    pub fn collect(
        &mut self,
        inbound: InboundCommand,
        session: &SessionRuntime,
        schedule: &mut ObservationSchedule,
        input: &mut StepInput,
    ) {
        match inbound.payload {
            InboundPayload::SnapshotRequest => inbound.reply_snapshot(session, schedule),
            InboundPayload::Command(command) => {
                input.remote.push(command);
                self.0.push((inbound.seq, inbound.responder));
            }
        }
    }

    pub fn deliver(self, session: &SessionRuntime, transition: &Transition) {
        debug_assert_eq!(self.0.len(), transition.command_outcomes.len());
        let mut hash = None;
        for ((seq, responder), outcome) in self.0.into_iter().zip(&transition.command_outcomes) {
            match outcome {
                Ok(before) => {
                    let identity = hash.get_or_insert_with(|| {
                        observation_hash(session.snapshot(), &transition.events)
                    });
                    let mut ack = create_applied_ack(seq, seq, session.logical_step(), *identity);
                    if responder.include_before {
                        ack.before = before.map(|b| BeforeSnapshot {
                            episode_id: b.episode_id,
                            active_id: b.active_id,
                            active: b.active.map(Into::into),
                        });
                    }
                    responder.send_ack(ack);
                }
                Err(CommandError::PreconditionFailed(reason)) => {
                    let mut error = create_error(
                        seq,
                        ErrorCode::PreconditionFailed,
                        "action precondition failed",
                    );
                    error.decision_step = Some(session.logical_step());
                    error.reason = Some(match reason {
                        GuardFailure::IdentityExhausted => GuardReason::IdentityExhausted,
                        GuardFailure::EpisodeMismatch => GuardReason::EpisodeMismatch,
                        GuardFailure::NoActive => GuardReason::NoActive,
                        GuardFailure::ActiveIdMismatch => GuardReason::ActiveIdMismatch,
                        GuardFailure::XMismatch => GuardReason::XMismatch,
                        GuardFailure::RotationMismatch => GuardReason::RotationMismatch,
                        GuardFailure::YMismatch => GuardReason::YMismatch,
                    });
                    responder.send_error(error);
                }
                Err(CommandError::Place(error)) => {
                    responder.send_error(create_error(
                        seq,
                        map_place_error_code(*error),
                        error.message(),
                    ));
                }
            }
        }
    }
}
