use serde::{Deserialize, Serialize};

/// Pagination configuration shared by Web and Windows incremental sync loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPageConfig {
    pub page_limit: u32,
    pub max_pages: usize,
}

impl Default for SyncPageConfig {
    fn default() -> Self {
        Self {
            page_limit: 500,
            max_pages: 50,
        }
    }
}

/// Structured sync transport/protocol failure categories shared across clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncFailure {
    /// HTTP 401 — session invalid or revoked; retries must stop until re-authenticated.
    Unauthorized,
    /// HTTP 410 — cursor too old or server reset; requires a single full mirror reset from rev 0.
    ResyncRequired,
    /// HTTP 429 — server requested backoff for `retry_after_secs`.
    RateLimited { retry_after_secs: u64 },
    /// Network or temporary 5xx failure.
    Transient(String),
}

/// Next step after applying a single successful `/sync` page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPageDirective {
    /// Fetch the next page starting at `next_since`.
    Continue { next_since: u64 },
    /// Incremental sync caught up cleanly (or server returned no further revision progress).
    Done,
    /// Reached `max_pages` while server still reports `has_more = true`; caller must explicitly
    /// schedule continuation or mark sync incomplete rather than assuming full convergence.
    PausedAtPageLimit { next_since: u64 },
}

/// Next step after a `/sync` request fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncErrorDirective {
    /// Clear the remote mirror (preserving local settings / unrelated libraries) and restart from `since = 0`.
    FullResetAndRetry,
    /// Abort because a second 410 arrived after already resetting once in the same sync cycle.
    AbortResyncLoop,
    /// Clear session credentials and pause all sync retries until user signs in again.
    AuthExpired,
    /// Pause and retry after the server-advised rate-limit window.
    RetryAfter { secs: u64 },
    /// Mark offline and surface transient error.
    Offline(String),
}

/// Pure incremental sync pagination & recovery state machine shared by Web and Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncLoopState {
    since: u64,
    pages_fetched: usize,
    did_full_reset: bool,
    config: SyncPageConfig,
}

impl SyncLoopState {
    pub fn new(initial_since: u64, config: SyncPageConfig) -> Self {
        Self {
            since: initial_since,
            pages_fetched: 0,
            did_full_reset: false,
            config: SyncPageConfig {
                page_limit: config.page_limit.max(1),
                max_pages: config.max_pages.max(1),
            },
        }
    }

    pub fn next_since(&self) -> u64 {
        self.since
    }

    pub fn page_limit(&self) -> u32 {
        self.config.page_limit
    }

    pub fn did_full_reset(&self) -> bool {
        self.did_full_reset
    }

    pub fn pages_fetched(&self) -> usize {
        self.pages_fetched
    }

    /// Decide whether to fetch another page, finish cleanly, or pause at the page cap.
    pub fn on_page_ok(&mut self, next_rev: u64, has_more: bool) -> SyncPageDirective {
        self.pages_fetched += 1;
        // No-progress guard: if server says `has_more` but didn't advance past `since`, stop to avoid looping.
        if !has_more || next_rev <= self.since {
            if next_rev > self.since {
                self.since = next_rev;
            }
            return SyncPageDirective::Done;
        }
        self.since = next_rev;
        if self.pages_fetched >= self.config.max_pages {
            SyncPageDirective::PausedAtPageLimit { next_since: next_rev }
        } else {
            SyncPageDirective::Continue { next_since: next_rev }
        }
    }

    /// Decide recovery action for a failed `/sync` page.
    pub fn on_error(&mut self, failure: &SyncFailure) -> SyncErrorDirective {
        match failure {
            SyncFailure::ResyncRequired => {
                if !self.did_full_reset {
                    self.did_full_reset = true;
                    self.since = 0;
                    self.pages_fetched = 0;
                    SyncErrorDirective::FullResetAndRetry
                } else {
                    SyncErrorDirective::AbortResyncLoop
                }
            }
            SyncFailure::Unauthorized => SyncErrorDirective::AuthExpired,
            SyncFailure::RateLimited { retry_after_secs } => SyncErrorDirective::RetryAfter {
                secs: (*retry_after_secs).max(1),
            },
            SyncFailure::Transient(msg) => SyncErrorDirective::Offline(msg.clone()),
        }
    }
}

/// Single-flight sync trigger coalescer ensuring concurrent triggers collapse into at most one
/// follow-up pass after the active sync finishes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SyncFlightCoalescer {
    in_flight: bool,
    pending: bool,
}

impl SyncFlightCoalescer {
    /// Attempt to start a sync round. Returns `true` if caller owns the active flight;
    /// returns `false` if a sync is already running (marking a follow-up round pending).
    pub fn try_start(&mut self) -> bool {
        if self.in_flight {
            self.pending = true;
            false
        } else {
            self.in_flight = true;
            self.pending = false;
            true
        }
    }

    /// Complete the current round. Returns `true` if another round was requested while running
    /// (keeping `in_flight = true`), or `false` if the flight is now idle.
    pub fn finish_round(&mut self) -> bool {
        if self.pending {
            self.pending = false;
            true
        } else {
            self.in_flight = false;
            false
        }
    }

    pub fn is_in_flight(&self) -> bool {
        self.in_flight
    }

    pub fn reset(&mut self) {
        self.in_flight = false;
        self.pending = false;
    }
}

/// Monotonic session generation isolating async sync/SSE results across logout, re-login,
/// and server switches so stale responses can never mutate a newer session or library.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SyncSessionEpoch {
    epoch: u64,
}

impl SyncSessionEpoch {
    pub fn current(&self) -> u64 {
        self.epoch
    }

    pub fn advance(&mut self) -> u64 {
        self.epoch = self.epoch.wrapping_add(1);
        self.epoch
    }

    pub fn is_current(&self, captured: u64) -> bool {
        self.epoch == captured
    }
}
