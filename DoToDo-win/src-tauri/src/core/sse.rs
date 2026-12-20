use crate::core::api::ApiClient;
use crate::core::error::CoreError;
use dotodo_protocol::SseEvent;
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, watch};

/// Incremental SSE wire parser turning arbitrary UTF-8 byte chunks into `SseEvent` frames.
#[derive(Debug, Default)]
pub struct SseFrameParser {
    line_buf: String,
    event_name: Option<String>,
    data_lines: Vec<String>,
}

impl SseFrameParser {
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let text = String::from_utf8_lossy(chunk);
        self.line_buf.push_str(&text);
        let mut out = Vec::new();
        while let Some(pos) = self.line_buf.find('\n') {
            let mut line = self.line_buf[..pos].to_string();
            self.line_buf.drain(..=pos);
            if line.ends_with('\r') {
                line.pop();
            }
            if let Some(ev) = self.process_line(&line) {
                out.push(ev);
            }
        }
        out
    }

    fn process_line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            return self.flush_frame();
        }
        if line.starts_with(':') {
            return None; // SSE heartbeat / comment
        }
        if let Some(rest) = line.strip_prefix("event:") {
            self.event_name = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            let value = rest.strip_prefix(' ').unwrap_or(rest);
            self.data_lines.push(value.to_string());
        }
        None
    }

    fn flush_frame(&mut self) -> Option<SseEvent> {
        let name = self.event_name.take();
        if self.data_lines.is_empty() {
            return None;
        }
        let payload = self.data_lines.join("\n");
        self.data_lines.clear();
        let event_name = name.as_deref().unwrap_or("message");
        SseEvent::from_event_and_data(event_name, &payload).ok()
    }
}

/// Exponential backoff with cap (`1s -> 2s -> 4s -> 8s -> 16s -> 30s`).
#[derive(Debug, Clone)]
pub struct ReconnectBackoff {
    current_secs: u64,
    max_secs: u64,
}

impl Default for ReconnectBackoff {
    fn default() -> Self {
        Self {
            current_secs: 1,
            max_secs: 30,
        }
    }
}

impl ReconnectBackoff {
    pub fn next_delay(&mut self) -> Duration {
        let delay = Duration::from_secs(self.current_secs);
        self.current_secs = (self.current_secs.saturating_mul(2)).min(self.max_secs);
        delay
    }

    pub fn reset(&mut self) {
        self.current_secs = 1;
    }
}

#[derive(Debug)]
pub enum SseSignal {
    Event(SseEvent),
    Disconnected,
    Unauthorized,
}

/// Long-lived SSE loop authenticating with `Authorization: Bearer <token>` against the
/// currently configured server URL. Reacts immediately to `wake` (login, server URL change,
/// or OS wake-from-sleep) and exits cleanly on `shutdown`.
pub async fn run_sse_loop<F, Fut>(
    api: Arc<dyn ApiClient>,
    wake: Arc<Notify>,
    mut shutdown: watch::Receiver<bool>,
    on_signal: F,
) where
    F: Fn(SseSignal) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let http = reqwest::Client::new();
    let mut backoff = ReconnectBackoff::default();

    loop {
        if *shutdown.borrow() {
            break;
        }
        let (Some(url), Some(token)) = (api.events_stream_url(), api.token()) else {
            tokio::select! {
                _ = wake.notified() => {
                    backoff.reset();
                    continue;
                }
                _ = shutdown.changed() => break,
            }
        };

        let resp = tokio::select! {
            res = http
                .get(&url)
                .header("Accept", "text/event-stream")
                .header("Cache-Control", "no-cache")
                .bearer_auth(&token)
                .send() => res,
            _ = wake.notified() => {
                backoff.reset();
                continue;
            }
            _ = shutdown.changed() => break,
        };

        match resp {
            Ok(r) if r.status().as_u16() == 401 => {
                on_signal(SseSignal::Unauthorized).await;
                backoff.reset();
                tokio::select! {
                    _ = wake.notified() => continue,
                    _ = shutdown.changed() => break,
                }
            }
            Ok(r) if r.status().is_success() => {
                backoff.reset();
                let mut parser = SseFrameParser::default();
                let mut stream = r.bytes_stream();
                loop {
                    tokio::select! {
                        next = stream.next() => match next {
                            Some(Ok(bytes)) => {
                                for ev in parser.feed(&bytes) {
                                    on_signal(SseSignal::Event(ev)).await;
                                }
                            }
                            Some(Err(_)) | None => {
                                on_signal(SseSignal::Disconnected).await;
                                break;
                            }
                        },
                        _ = wake.notified() => {
                            backoff.reset();
                            break;
                        }
                        _ = shutdown.changed() => return,
                    }
                }
            }
            Ok(_) | Err(_) => {
                on_signal(SseSignal::Disconnected).await;
            }
        }

        let wait = backoff.next_delay();
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = wake.notified() => {
                backoff.reset();
            }
            _ = shutdown.changed() => break,
        }
    }
}

/// Convert SSE errors cleanly when callers need a diagnostic string.
pub fn map_sse_err(err: impl std::fmt::Display) -> CoreError {
    CoreError::Network(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dotodo_protocol::{ItemId, SessionId, Timestamp};

    #[test]
    fn parses_chunked_sse_frames_with_comments_and_crlf() {
        let mut parser = SseFrameParser::default();
        let sid = SessionId::new();
        let ts: Timestamp = "2026-12-20T11:00:00+08:00".parse().unwrap();
        let hello = SseEvent::Hello {
            session_id: sid,
            rev: 7,
            server_time: ts,
        };
        let changed = SseEvent::Changed {
            rev: 8,
            item_ids: vec![ItemId::new()],
            origin_session: Some(sid),
        };
        let wire = format!(
            ": keep-alive\r\nevent: {}\r\ndata: {}\r\n\r\nevent: {}\ndata: {}\n\n",
            hello.event_name(),
            hello.payload_json().unwrap(),
            changed.event_name(),
            changed.payload_json().unwrap()
        );

        let mid = wire.len() / 2;
        let mut parsed = parser.feed(&wire.as_bytes()[..mid]);
        parsed.extend(parser.feed(&wire.as_bytes()[mid..]));
        assert_eq!(parsed, vec![hello, changed]);
    }

    #[test]
    fn exponential_backoff_caps_and_resets() {
        let mut b = ReconnectBackoff::default();
        let seq: Vec<u64> = (0..7).map(|_| b.next_delay().as_secs()).collect();
        assert_eq!(seq, vec![1, 2, 4, 8, 16, 30, 30]);
        b.reset();
        assert_eq!(b.next_delay().as_secs(), 1);
    }
}
