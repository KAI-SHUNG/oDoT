use client_core::{
    SyncErrorDirective, SyncFailure, SyncFlightCoalescer, SyncLoopState, SyncPageConfig,
    SyncPageDirective, SyncSessionEpoch,
};

#[test]
fn sync_loop_handles_pagination_no_progress_and_page_limit_explicitly() {
    let mut loop_state = SyncLoopState::new(
        100,
        SyncPageConfig {
            page_limit: 200,
            max_pages: 2,
        },
    );
    assert_eq!(loop_state.next_since(), 100);
    assert_eq!(
        loop_state.on_page_ok(200, true),
        SyncPageDirective::Continue { next_since: 200 }
    );
    // Page 2 reaches max_pages while has_more is still true -> explicitly paused!
    assert_eq!(
        loop_state.on_page_ok(350, true),
        SyncPageDirective::PausedAtPageLimit { next_since: 350 }
    );

    // No-progress guard: has_more=true but next_rev <= since terminates cleanly
    let mut stalled = SyncLoopState::new(50, SyncPageConfig::default());
    assert_eq!(stalled.on_page_ok(50, true), SyncPageDirective::Done);
}

#[test]
fn sync_loop_allows_single_410_full_reset_and_handles_401_429_and_transient() {
    let mut state = SyncLoopState::new(900, SyncPageConfig::default());

    // First 410 resets cursor to 0 and requests FullResetAndRetry
    assert_eq!(
        state.on_error(&SyncFailure::ResyncRequired),
        SyncErrorDirective::FullResetAndRetry
    );
    assert_eq!(state.next_since(), 0);
    assert!(state.did_full_reset());

    // Second 410 in the same cycle aborts instead of looping infinitely
    assert_eq!(
        state.on_error(&SyncFailure::ResyncRequired),
        SyncErrorDirective::AbortResyncLoop
    );

    // 401 pauses retries for re-authentication
    assert_eq!(
        state.on_error(&SyncFailure::Unauthorized),
        SyncErrorDirective::AuthExpired
    );

    // 429 preserves server Retry-After
    assert_eq!(
        state.on_error(&SyncFailure::RateLimited {
            retry_after_secs: 45
        }),
        SyncErrorDirective::RetryAfter { secs: 45 }
    );

    // Transient network failure transitions to offline
    assert_eq!(
        state.on_error(&SyncFailure::Transient("timeout".into())),
        SyncErrorDirective::Offline("timeout".into())
    );
}

#[test]
fn coalescer_and_session_epoch_isolate_concurrent_triggers_and_stale_sessions() {
    let mut coalescer = SyncFlightCoalescer::default();
    assert!(coalescer.try_start());
    assert!(!coalescer.try_start());
    assert!(!coalescer.try_start());
    // Multiple triggers collapse into exactly one follow-up pass
    assert!(coalescer.finish_round());
    assert!(!coalescer.finish_round());
    assert!(!coalescer.is_in_flight());

    let mut epoch = SyncSessionEpoch::default();
    let e0 = epoch.current();
    assert!(epoch.is_current(e0));
    let e1 = epoch.advance();
    assert!(!epoch.is_current(e0));
    assert!(epoch.is_current(e1));
}
