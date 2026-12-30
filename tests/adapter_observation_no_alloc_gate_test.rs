use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use tetris_adapter::adapter::server::build_observation;
use tetris_core::core::GameState;
use tetris_core::types::GameAction;

struct CountingAlloc;

static COUNT_ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe {
            if COUNT_ENABLED.load(Ordering::Relaxed) {
                let _ = layout;
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            System.alloc(layout)
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        unsafe {
            if COUNT_ENABLED.load(Ordering::Relaxed) {
                let _ = (layout, new_size);
                ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            }
            System.realloc(ptr, layout, new_size)
        }
    }
}

fn with_alloc_counting<F: FnOnce()>(f: F) -> usize {
    ALLOC_COUNT.store(0, Ordering::Relaxed);
    COUNT_ENABLED.store(true, Ordering::Relaxed);
    f();
    COUNT_ENABLED.store(false, Ordering::Relaxed);
    ALLOC_COUNT.load(Ordering::Relaxed)
}

#[test]
fn adapter_observation_build_and_serialize_is_allocation_free() {
    let count = with_alloc_counting(|| {
        for command in [
            r#"{"type":"command","seq":5,"ts":1,"mode":"action","actions":["hardDrop"],"precondition":{"episode_id":0,"active_id":1,"y_range":{"min":-1,"max":3}}}"#,
            r#"{"type":"command","seq":4,"ts":1,"mode":"action","actions":["rotateCw"],"precondition":{"episode_id":2,"active_id":5,"rotation":"north","x":3,"y":-1},"include_before":true}"#,
            r#"{"type":"command","seq":2,"ts":1,"mode":"action","actions":["moveLeft","hardDrop"]}"#,
            r#"{"type":"command","seq":3,"ts":1,"mode":"place","place":{"rotation":"north","x":3,"useHold":true}}"#,
        ] {
            std::hint::black_box(
                tetris_adapter_protocol::protocol::parse_message(command).unwrap(),
            );
        }
    });
    assert_eq!(count, 0, "command decoding allocated");
    let mut gs = GameState::new(1);
    gs.start();

    let mut snap = gs.snapshot();
    let mut last_board_id = gs.board_id();
    gs.snapshot_board_into(&mut snap);

    // Pre-allocate a buffer large enough for observation JSON.
    let mut buf: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut seq: u64 = 1;

    // Warm-up.
    if gs.board_id() != last_board_id {
        last_board_id = gs.board_id();
        gs.snapshot_board_into(&mut snap);
    }
    gs.snapshot_meta_into(&mut snap);
    let obs0 = build_observation(seq, 0, &snap, &[]);
    buf.clear();
    serde_json::to_writer(&mut buf, &obs0).unwrap();

    let allocs = with_alloc_counting(|| {
        for i in 0..200 {
            seq = seq.wrapping_add(1);
            if i % 8 == 0 {
                let _ = gs.apply_action(GameAction::HardDrop);
                let _ = gs.tick(16, false);
                if gs.game_over() {
                    let _ = gs.apply_action(GameAction::Restart);
                }
            } else {
                let _ = gs.tick(16, false);
            }
            if gs.board_id() != last_board_id {
                last_board_id = gs.board_id();
                gs.snapshot_board_into(&mut snap);
            }
            gs.snapshot_meta_into(&mut snap);
            let obs = build_observation(seq, 0, &snap, &[]);
            buf.clear();
            serde_json::to_writer(&mut buf, &obs).unwrap();
        }
    });

    assert!(allocs == 0);
}
