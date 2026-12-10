use crate::Cancel;
use crossbeam_channel::{bounded, select, Receiver, Sender};
use oxap_provider::Event as StreamEvent;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const DEFAULT_FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
const FIRST_BYTE_FAILURE: &str = "the provider timed out before the first byte";
const IDLE_FAILURE: &str = "the provider stream timed out";
const PROVIDER_CANCELLED: &str = "request cancelled";

pub(crate) struct Watchdog {
    attempt: Cancel,
    stalled: Arc<AtomicBool>,
    kick: Sender<()>,
    started: bool,
}

impl Watchdog {
    pub(crate) fn start(attempt: Cancel, first_byte: Duration, idle: Duration) -> Watchdog {
        let stalled = Arc::new(AtomicBool::new(false));
        let (kick, kicks) = bounded::<()>(1);
        let idle = or_default(idle, DEFAULT_IDLE_TIMEOUT);
        let mut limit = or_default(first_byte, DEFAULT_FIRST_BYTE_TIMEOUT);
        let (watched, flag) = (attempt.clone(), Arc::clone(&stalled));
        thread::spawn(move || loop {
            select! {
                recv(kicks) -> kicked => match kicked {
                    Ok(()) => limit = idle,
                    Err(_) => return,
                },
                recv(watched.done()) -> _ => return,
                default(limit) => {
                    flag.store(true, Ordering::SeqCst);
                    return watched.cancel();
                }
            }
        });
        Watchdog {
            attempt,
            stalled,
            kick,
            started: false,
        }
    }

    pub(crate) fn done(&self) -> Receiver<()> {
        self.attempt.done()
    }

    pub(crate) fn saw(&mut self, event: &StreamEvent) {
        if !matches!(
            event,
            StreamEvent::Start { .. } | StreamEvent::Keepalive | StreamEvent::Error { .. }
        ) {
            self.started = true;
            let _ = self.kick.try_send(());
        }
    }

    pub(crate) fn finish(&self, refusal: Option<String>) -> Option<String> {
        let stalled = self.stalled.load(Ordering::SeqCst);
        self.attempt.cancel();
        if !stalled
            || refusal
                .as_deref()
                .is_some_and(|reason| reason != PROVIDER_CANCELLED)
        {
            return refusal;
        }
        let reason = if self.started {
            IDLE_FAILURE
        } else {
            FIRST_BYTE_FAILURE
        };
        Some(reason.to_string())
    }
}

pub(crate) fn or_default(value: Duration, fallback: Duration) -> Duration {
    if value.is_zero() {
        fallback
    } else {
        value
    }
}
