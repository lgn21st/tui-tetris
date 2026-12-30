use arrayvec::ArrayVec;
use tetris_core::types::{GameAction, TICK_MS};
use tetris_session::engine::session::{
    ActionPrecondition, CommandError, GameCommand, GuardFailure, SessionRuntime, StepInput,
};

#[test]
fn session_applies_remote_commands_before_local_actions_and_ticks_once() {
    let mut session = SessionRuntime::new(1);
    let input = StepInput::default()
        .with_remote(GameCommand::action(GameAction::HardDrop))
        .with_local(GameAction::MoveLeft);

    let first_piece_id = session.game().piece_id();
    let result = session.transition(&input);

    assert_eq!(result.command_outcomes.len(), 1);
    assert!(result.command_outcomes[0].is_ok());
    assert_eq!(session.game().piece_id(), first_piece_id + 1);
    assert_eq!(session.game().step_in_piece(), 1);

    let active = session.game().active().expect("new active piece");
    assert_eq!(active.x, 2, "local movement must target the new piece");
}

#[test]
fn session_returns_each_core_event_once() {
    let mut session = SessionRuntime::new(1);
    let input = StepInput::default().with_remote(GameCommand::action(GameAction::HardDrop));

    let locked = session.transition(&input);
    assert_eq!(locked.events.len(), 1);

    let next = session.transition(&StepInput::default());
    assert!(next.events.is_empty());
}

#[test]
fn session_keeps_ordered_events_for_multiple_locks_in_one_step() {
    let mut session = SessionRuntime::new(1);
    let mut actions = ArrayVec::new();
    actions.push(GameAction::HardDrop);
    actions.push(GameAction::HardDrop);
    let input = StepInput::default().with_remote(GameCommand::Actions {
        actions,
        precondition: None,
        restart_seed: None,
    });

    let result = session.transition(&input);
    assert_eq!(result.events.len(), 2);
    assert!(result.events.iter().all(|event| event.locked));
}

#[test]
fn session_reports_metadata_only_tick_changes() {
    let mut session = SessionRuntime::new(1);
    let before = session.snapshot().step_in_piece;

    let result = session.transition(&StepInput::default());

    assert!(result.changed);
    assert_eq!(session.snapshot().step_in_piece, before + 1);
}

#[test]
fn session_snapshot_store_keeps_board_and_metadata_coherent() {
    let mut session = SessionRuntime::new(1);
    let initial_board_id = session.snapshot().board_id;
    let initial_piece_id = session.snapshot().piece_id;

    let input = StepInput::default().with_remote(GameCommand::action(GameAction::HardDrop));
    let result = session.transition(&input);

    assert!(result.changed);
    assert!(session.snapshot().board_id > initial_board_id);
    assert!(session.snapshot().piece_id > initial_piece_id);
    assert_eq!(session.snapshot().board_id, session.game().board_id());
    assert_eq!(session.snapshot().piece_id, session.game().piece_id());
    assert!(
        session
            .snapshot()
            .board
            .iter()
            .flatten()
            .any(|cell| *cell != 0)
    );
}

#[test]
fn equal_session_inputs_produce_equal_snapshots() {
    let mut a = SessionRuntime::new(42);
    let mut b = SessionRuntime::new(42);
    let commands = [
        GameCommand::action(GameAction::MoveLeft),
        GameCommand::action(GameAction::RotateCw),
    ];
    let mut input = StepInput::default();
    input.remote.extend(commands);

    for _ in 0..100 {
        let a_result = a.transition(&input);
        let b_result = b.transition(&input);
        assert_eq!(a_result.events, b_result.events);
        assert_eq!(a.snapshot(), b.snapshot());
        assert_eq!(a.game().step_in_piece(), b.game().step_in_piece());
        assert_eq!(TICK_MS, 16);
    }
}

#[test]
fn cached_snapshot_matches_full_projection_across_restarts() {
    use GameAction::*;
    for seed in 1..=32 {
        let mut session = SessionRuntime::new(seed);
        for input in [
            StepInput::default().with_local(HardDrop),
            StepInput::default()
                .with_local(Restart)
                .with_local(MoveLeft)
                .with_local(HardDrop),
            StepInput::default(),
            StepInput::default()
                .with_remote(GameCommand::action(Restart))
                .with_local(HardDrop),
            StepInput::default().with_local(Pause),
            StepInput::default().with_local(Pause).with_local(HardDrop),
        ] {
            session.transition(&input);
            let mut full = tetris_core::core::GameSnapshot::default();
            session.game().snapshot_into(&mut full);
            assert_eq!(session.snapshot(), &full);
        }
    }
}

#[test]
fn event_limit_does_not_limit_gameplay() {
    let mut session = SessionRuntime::new(1);
    let mut input = StepInput::default();
    input.local.extend([GameAction::HardDrop; 6]);
    let result = session.transition(&input);
    assert_eq!(session.snapshot().board_id, 6);
    assert_eq!(result.events.len(), 4);
    assert!(session.transition(&StepInput::default()).events.is_empty());
}

fn guard(session: &SessionRuntime) -> ActionPrecondition {
    let s = session.snapshot();
    ActionPrecondition {
        episode_id: s.episode_id,
        active_id: s.active_id,
        x: None,
        y: None,
        rotation: None,
    }
}

fn guarded(p: ActionPrecondition) -> GameCommand {
    GameCommand::Actions {
        actions: [GameAction::MoveLeft, GameAction::HardDrop]
            .into_iter()
            .collect(),
        restart_seed: None,
        precondition: Some(p),
    }
}

#[test]
fn gravity_changes_pose_but_not_instance_and_rejection_is_atomic() {
    let mut session = SessionRuntime::new(3);
    let identity = guard(&session);
    let initial = session.game().active().unwrap();
    for _ in 0..100 {
        session.transition(&StepInput::default());
        if session.game().active().unwrap().y != initial.y {
            break;
        }
    }
    let actual = session.game().active().unwrap();
    assert_ne!(actual.y, initial.y);
    let input = StepInput::default()
        .with_remote(guarded(ActionPrecondition {
            y: Some(initial.y.into()),
            ..identity
        }))
        .with_remote(guarded(identity))
        .with_remote(guarded(identity));
    let result = session.transition(&input);
    assert_eq!(
        result.command_outcomes[0],
        Err(CommandError::PreconditionFailed(GuardFailure::YMismatch))
    );
    assert_eq!(
        result.command_outcomes[1].unwrap().unwrap().active,
        Some(actual.into())
    );
    assert_eq!(
        result.command_outcomes[2],
        Err(CommandError::PreconditionFailed(
            GuardFailure::ActiveIdMismatch
        ))
    );
    assert_eq!(session.snapshot().piece_id, 2);
}

#[test]
fn hold_and_restart_invalidate_old_guards_and_replay_preserves_them() {
    use tetris_session::engine::replay::{ReplayTape, replay_and_verify};
    let mut session = SessionRuntime::new(3);
    let first = guard(&session);
    let setup = StepInput::default()
        .with_remote(GameCommand::action(GameAction::Hold))
        .with_remote(GameCommand::action(GameAction::HardDrop));
    session.transition(&setup);
    let old = guard(&session);
    let piece = session.snapshot().piece_id;
    let swap = StepInput::default()
        .with_remote(GameCommand::action(GameAction::Hold))
        .with_remote(guarded(old));
    let result = session.transition(&swap);
    assert_eq!(session.snapshot().piece_id, piece);
    assert_ne!(guard(&session).active_id, old.active_id);
    assert_eq!(
        result.command_outcomes[1],
        Err(CommandError::PreconditionFailed(
            GuardFailure::ActiveIdMismatch
        ))
    );
    let restart = StepInput::default()
        .with_remote(GameCommand::action(GameAction::Restart))
        .with_remote(guarded(first));
    assert_eq!(
        session.transition(&restart).command_outcomes[1],
        Err(CommandError::PreconditionFailed(
            GuardFailure::EpisodeMismatch
        ))
    );
    assert_eq!(guard(&session).active_id, first.active_id);
    let pose = session.game().active().unwrap();
    let exact = ActionPrecondition {
        x: Some(pose.x),
        y: Some(pose.y.into()),
        rotation: Some(pose.rotation),
        ..guard(&session)
    };
    let tape = ReplayTape::record(
        3,
        vec![
            setup,
            swap,
            restart,
            StepInput::default().with_remote(guarded(exact)),
        ],
    );
    let decoded = ReplayTape::decode(&tape.encode()).unwrap();
    assert_eq!(decoded.records(), tape.records());
    replay_and_verify(&decoded).unwrap();
}

#[test]
fn rotation_guard_reads_the_live_piece_and_failure_preserves_the_tick() {
    let mut session = SessionRuntime::new(1);
    let mut reference = SessionRuntime::new(1);
    let stale = ActionPrecondition {
        rotation: Some(session.game().active().unwrap().rotation),
        ..guard(&session)
    };
    let input = StepInput::default().with_remote(GameCommand::action(GameAction::RotateCw));
    reference.transition(&input);
    let result = session.transition(&input.with_remote(guarded(stale)));
    assert_eq!(
        result.command_outcomes[1],
        Err(CommandError::PreconditionFailed(
            GuardFailure::RotationMismatch
        ))
    );
    assert_eq!(session.snapshot(), reference.snapshot());
    assert_eq!(session.logical_step(), reference.logical_step());
}

#[test]
fn blocked_rotation_is_processed_without_a_pose_change() {
    use tetris_core::{
        core::GameState,
        types::{BOARD_HEIGHT, BOARD_WIDTH, PieceKind},
    };
    let mut game = GameState::new(1);
    game.start();
    for _ in 0..5 {
        game.apply_action(GameAction::SoftDrop);
    }
    let piece = game.active().unwrap();
    for y in 0..BOARD_HEIGHT as i8 {
        for x in 0..BOARD_WIDTH as i8 {
            if !piece.shape().contains(&(x - piece.x, y - piece.y)) {
                game.board_mut().set(x, y, Some(PieceKind::I));
            }
        }
    }
    let mut session = SessionRuntime::from_game(game);
    let result = session
        .transition(&StepInput::default().with_remote(GameCommand::action(GameAction::RotateCw)));
    assert!(result.command_outcomes[0].is_ok());
    assert_eq!(session.game().active(), Some(piece));
}

#[test]
fn absent_piece_rejects_guards_but_unguarded_restart_reports_absence() {
    let mut session = SessionRuntime::from_game(tetris_core::core::GameState::new(1));
    assert!(session.game().active().is_none());
    let input = StepInput::default()
        .with_remote(guarded(guard(&session)))
        .with_remote(GameCommand::action(GameAction::Restart));
    let result = session.transition(&input);
    assert_eq!(
        result.command_outcomes[0],
        Err(CommandError::PreconditionFailed(GuardFailure::NoActive))
    );
    assert_eq!(result.command_outcomes[1].unwrap().unwrap().active, None);
    assert!(session.game().active().is_some());
}

#[test]
fn inclusive_height_guards_and_rejections_round_trip_in_ttr2() {
    use tetris_session::engine::replay::{ReplayTape, replay_and_verify};
    use tetris_session::engine::session::HeightGuard;
    let origin = SessionRuntime::new(3);
    let y = origin.game().active().unwrap().y;
    for (min, max, ok) in [
        (y, y, true),
        (y, y + 1, true),
        (y - 1, y, true),
        (-128, 127, true),
        (y + 1, 127, false),
        (-128, y - 1, false),
    ] {
        let p = ActionPrecondition {
            y: Some(HeightGuard::new(min, max).unwrap()),
            ..guard(&origin)
        };
        let input = StepInput::default().with_remote(guarded(p));
        let mut session = SessionRuntime::new(3);
        let result = session.transition(&input);
        if ok {
            assert!(result.command_outcomes[0].is_ok());
        } else {
            assert_eq!(
                result.command_outcomes[0],
                Err(CommandError::PreconditionFailed(GuardFailure::YMismatch))
            );
        }
        assert_eq!(session.game().piece_id(), if ok { 2 } else { 1 });
        let tape = ReplayTape::record(3, [input]);
        let encoded = tape.encode();
        let decoded = ReplayTape::decode(&encoded).unwrap();
        assert_eq!(decoded.records(), tape.records());
        replay_and_verify(&decoded).unwrap();
        if min == -128 && max == 127 {
            let invalid = String::from_utf8(encoded)
                .unwrap()
                .replace("-128..127", "5..2");
            assert!(ReplayTape::decode(invalid.as_bytes()).is_err());
        }
    }
    assert!(HeightGuard::new(1, 0).is_none());
}

#[test]
fn restart_seed_is_consumed_once_and_later_actions_choose_final_state() {
    let mut session = SessionRuntime::new(3);
    let group = |second| GameCommand::Actions {
        actions: [GameAction::Restart, second].into_iter().collect(),
        restart_seed: Some(42),
        precondition: None,
    };
    let result = session.transition(&StepInput::default().with_remote(group(GameAction::Pause)));
    assert!(result.command_outcomes[0].is_ok());
    assert!(session.game().paused());
    assert_eq!(session.snapshot().seed, 42);
    let mut expected = SessionRuntime::new(42);
    expected
        .transition(&StepInput::default().with_remote(GameCommand::action(GameAction::Restart)));
    session.transition(&StepInput::default().with_remote(group(GameAction::Restart)));
    assert_eq!(session.snapshot().episode_id, 3);
    assert_eq!(session.snapshot().seed, expected.snapshot().seed);
}
