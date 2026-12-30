//! Deterministic application-level game session.
//!
//! This module is the single transition boundary shared by interactive,
//! headless, adapter, and test runners. Platform code collects commands; the
//! session applies them in a stable order and advances the core exactly once.

use arrayvec::ArrayVec;

use crate::engine::place::{PlaceError, apply_place};
use tetris_core::core::{GameSnapshot, GameState};
use tetris_core::types::{CoreLastEvent, GameAction, MAX_CORE_EVENTS, Rotation, TICK_MS};

pub const MAX_COMMANDS_PER_STEP: usize = 32;
pub const MAX_LOCAL_ACTIONS_PER_STEP: usize = 64;
pub const MAX_EVENTS_PER_STEP: usize = MAX_CORE_EVENTS;

/// A platform-neutral command accepted at a fixed-step boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameCommand {
    Actions {
        actions: ArrayVec<GameAction, 32>,
        restart_seed: Option<u32>,
        precondition: Option<ActionPrecondition>,
    },
    Place {
        x: i8,
        rotation: Rotation,
        use_hold: bool,
    },
}

impl GameCommand {
    pub fn action(action: GameAction) -> Self {
        let mut actions = ArrayVec::new();
        actions.push(action);
        Self::Actions {
            actions,
            restart_seed: None,
            precondition: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionPrecondition {
    pub episode_id: u32,
    pub active_id: u32,
    pub x: Option<i8>,
    pub y: Option<HeightGuard>,
    pub rotation: Option<Rotation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionBefore {
    pub episode_id: u32,
    pub active_id: u32,
    pub active: Option<tetris_core::core::ActiveSnapshot>,
}

/// A single inclusive interval. Exact guards use equal endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeightGuard {
    pub(super) min: i8,
    pub(super) max: i8,
}

impl HeightGuard {
    pub fn new(min: i8, max: i8) -> Option<Self> {
        (min <= max).then_some(Self { min, max })
    }
}

impl From<i8> for HeightGuard {
    fn from(y: i8) -> Self {
        Self { min: y, max: y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardFailure {
    IdentityExhausted,
    EpisodeMismatch,
    NoActive,
    ActiveIdMismatch,
    XMismatch,
    RotationMismatch,
    YMismatch,
}

impl ActionPrecondition {
    // The first mismatch is observable. Keep this order consistent with SPEC §6.1.
    fn check(self, before: ActionBefore, unique: bool) -> Result<(), GuardFailure> {
        use GuardFailure::*;
        if !unique {
            return Err(IdentityExhausted);
        }
        if self.episode_id != before.episode_id {
            return Err(EpisodeMismatch);
        }
        let piece = before.active.ok_or(NoActive)?;
        if self.active_id != before.active_id {
            return Err(ActiveIdMismatch);
        }
        if self.x.is_some_and(|x| x != piece.x) {
            return Err(XMismatch);
        }
        if self.rotation.is_some_and(|r| r != piece.rotation) {
            return Err(RotationMismatch);
        }
        if self.y.is_some_and(|h| !(h.min..=h.max).contains(&piece.y)) {
            return Err(YMismatch);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    Place(PlaceError),
    PreconditionFailed(GuardFailure),
}

/// Actions carry the pose at dispatch. Placement has no action pose.
pub type CommandOutcome = Result<Option<ActionBefore>, CommandError>;

/// Complete input accepted at one authoritative logical-step boundary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepInput {
    pub remote: ArrayVec<GameCommand, MAX_COMMANDS_PER_STEP>,
    pub local: ArrayVec<GameAction, MAX_LOCAL_ACTIONS_PER_STEP>,
}

impl StepInput {
    pub fn with_remote(mut self, command: GameCommand) -> Self {
        self.remote.push(command);
        self
    }

    pub fn with_local(mut self, action: GameAction) -> Self {
        self.local.push(action);
        self
    }
}

/// Observable result of one authoritative logical transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    pub command_outcomes: ArrayVec<CommandOutcome, MAX_COMMANDS_PER_STEP>,
    pub events: ArrayVec<CoreLastEvent, MAX_EVENTS_PER_STEP>,
    pub changed: bool,
}

/// Coherent reusable projection of core state.
#[derive(Debug, Clone)]
pub struct SnapshotStore {
    snapshot: GameSnapshot,
    board_id: Option<u32>,
}

impl SnapshotStore {
    pub fn new(game: &GameState) -> Self {
        let mut store = Self {
            snapshot: GameSnapshot::default(),
            board_id: None,
        };
        store.refresh(game);
        store
    }

    pub fn refresh(&mut self, game: &GameState) -> &GameSnapshot {
        if self.snapshot.episode_id != game.episode_id() || self.board_id != Some(game.board_id()) {
            game.snapshot_board_into(&mut self.snapshot);
            self.board_id = Some(game.board_id());
        }
        game.snapshot_meta_into(&mut self.snapshot);
        &self.snapshot
    }

    pub fn get(&self) -> &GameSnapshot {
        &self.snapshot
    }
}

/// Owns the authoritative game and its coherent snapshot cache.
#[derive(Debug, Clone)]
pub struct SessionRuntime {
    game: GameState,
    snapshots: SnapshotStore,
    logical_step: u64,
}

impl SessionRuntime {
    pub fn new(seed: u32) -> Self {
        let mut game = GameState::new(seed);
        game.start();
        let snapshots = SnapshotStore::new(&game);
        Self {
            game,
            snapshots,
            logical_step: 0,
        }
    }

    /// Restores a session around an already constructed deterministic state.
    pub fn from_game(game: GameState) -> Self {
        let snapshots = SnapshotStore::new(&game);
        Self {
            game,
            snapshots,
            logical_step: 0,
        }
    }

    pub fn game(&self) -> &GameState {
        &self.game
    }

    pub fn snapshot(&self) -> &GameSnapshot {
        self.snapshots.get()
    }

    pub fn logical_step(&self) -> u64 {
        self.logical_step
    }

    /// Apply one complete input and advance exactly one logical transition.
    pub fn transition(&mut self, input: &StepInput) -> Transition {
        let before_snapshot = *self.snapshots.get();
        let mut command_outcomes = ArrayVec::new();

        for command in &input.remote {
            command_outcomes.push(apply_game_command(&mut self.game, command));
        }

        for &action in &input.local {
            let _ = self.game.apply_action(action);
        }

        let _ = self.game.tick(TICK_MS, false);
        let events = self.game.take_events();
        self.logical_step = self.logical_step.wrapping_add(1);
        self.snapshots.refresh(&self.game);
        let changed = *self.snapshots.get() != before_snapshot || !events.is_empty();

        Transition {
            command_outcomes,
            events,
            changed,
        }
    }
}

fn apply_game_command(game: &mut GameState, command: &GameCommand) -> CommandOutcome {
    match command {
        GameCommand::Actions {
            actions,
            restart_seed,
            precondition,
        } => {
            // The cached snapshot still represents the preceding step here.
            let before = ActionBefore {
                episode_id: game.episode_id(),
                active_id: game.active_id(),
                active: game.active().map(Into::into),
            };
            if let Some(guard) = precondition {
                guard
                    .check(before, game.identity_is_unique())
                    .map_err(CommandError::PreconditionFailed)?;
            }
            let mut restart_seed = *restart_seed;
            for &action in actions {
                if action == GameAction::Restart
                    && let Some(seed) = restart_seed.take()
                {
                    let _ = game.restart_with_seed(seed);
                    continue;
                }
                let _ = game.apply_action(action);
            }
            Ok(Some(before))
        }
        GameCommand::Place {
            x,
            rotation,
            use_hold,
        } => apply_place(game, *x, *rotation, *use_hold)
            .map(|_| None)
            .map_err(CommandError::Place),
    }
}

#[test]
fn guard_reports_only_the_first_failure_in_protocol_order() {
    use GuardFailure::*;
    let mut guard = ActionPrecondition {
        episode_id: 1,
        active_id: 1,
        x: Some(4),
        rotation: Some(Rotation::East),
        y: Some(HeightGuard::new(2, 5).unwrap()),
    };
    let mut before = ActionBefore {
        episode_id: 0,
        active_id: 0,
        active: None,
    };
    assert_eq!(guard.check(before, false), Err(IdentityExhausted));
    assert_eq!(guard.check(before, true), Err(EpisodeMismatch));
    before.episode_id = 1;
    assert_eq!(guard.check(before, true), Err(NoActive));
    before.active = Some(tetris_core::core::ActiveSnapshot {
        kind: tetris_core::types::PieceKind::T,
        rotation: Rotation::North,
        x: 3,
        y: 1,
    });
    assert_eq!(guard.check(before, true), Err(ActiveIdMismatch));
    before.active_id = 1;
    assert_eq!(guard.check(before, true), Err(XMismatch));
    guard.x = None;
    assert_eq!(guard.check(before, true), Err(RotationMismatch));
    guard.rotation = None;
    assert_eq!(guard.check(before, true), Err(YMismatch));
    for y in i8::MIN..=i8::MAX {
        before.active.as_mut().unwrap().y = y;
        assert_eq!(guard.check(before, true).is_ok(), (2..=5).contains(&y));
    }
}
