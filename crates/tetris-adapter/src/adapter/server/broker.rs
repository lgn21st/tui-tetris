//! Controller transitions run under a single broker write lock.
use crate::adapter::client_mailbox::ClientOutboundSender;
use tetris_adapter_protocol::protocol::{
    AssignedRole, ControlAction, ErrorCode, HelloMessage, RequestedRole,
};
#[derive(Default)]
pub(super) struct BrokerState {
    pub(super) clients: Vec<ClientHandle>,
    pub(super) controller_id: Option<usize>,
}

impl BrokerState {
    pub(super) fn is_controller(&self, client_id: usize) -> bool {
        self.controller_id == Some(client_id)
    }

    pub(super) fn clear_stale_controller(&mut self) {
        if self.controller_id.is_some_and(|id| {
            !self
                .clients
                .iter()
                .any(|c| c.id == id && c.outbound.is_live())
        }) {
            self.controller_id = self
                .clients
                .iter()
                .filter(|c| {
                    c.outbound.is_live()
                        && c.handshaken
                        && c.requested_role != RequestedRole::Observer
                })
                .map(|c| c.id)
                .min();
        }
    }

    pub(super) fn remove_and_promote(&mut self, id: usize) {
        self.clients.retain(|c| c.id != id);
        self.clear_stale_controller();
    }

    pub(super) fn handshake(
        &mut self,
        id: usize,
        hello: &HelloMessage,
    ) -> (AssignedRole, Option<usize>) {
        self.clear_stale_controller();
        let role = hello.requested.role.unwrap_or(RequestedRole::Auto);
        let client = self
            .clients
            .iter_mut()
            .find(|c| c.id == id)
            .expect("registered reader");
        client.handshaken = true;
        client.requested_role = role;
        client.stream_observations = hello.requested.stream_observations;
        if role != RequestedRole::Observer && self.controller_id.is_none() {
            self.controller_id = Some(id);
        }
        let assigned = if self.is_controller(id) {
            AssignedRole::Controller
        } else {
            AssignedRole::Observer
        };
        (assigned, self.controller_id)
    }

    pub(super) fn control(
        &mut self,
        id: usize,
        action: ControlAction,
    ) -> Result<(), (ErrorCode, &'static str)> {
        self.clear_stale_controller();
        match action {
            ControlAction::Claim if self.controller_id.is_some() && !self.is_controller(id) => {
                return Err((ErrorCode::ControllerActive, "Controller already assigned"));
            }
            ControlAction::Claim => self.controller_id = Some(id),
            ControlAction::Release if !self.is_controller(id) => {
                return Err((ErrorCode::NotController, "Only controller may release"));
            }
            ControlAction::Release => self.controller_id = None,
        }
        Ok(())
    }
}

/// Handle to a connected client
pub(super) struct ClientHandle {
    pub id: usize,
    pub requested_role: RequestedRole,
    pub stream_observations: bool,
    pub handshaken: bool,
    pub(super) outbound: ClientOutboundSender,
}
