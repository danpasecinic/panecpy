use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

#[derive(Default)]
struct SlotState {
    frame: Option<Arc<Frame>>,
    version: u64,
    closed: bool,
}

#[derive(Default)]
pub struct Slot {
    state: Mutex<SlotState>,
    changed: Condvar,
}

impl Slot {
    fn update(&self, change: impl FnOnce(&mut SlotState)) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        change(&mut state);
        state.version += 1;
        self.changed.notify_all();
    }

    pub fn publish(&self, frame: Frame) {
        self.update(|state| state.frame = Some(Arc::new(frame)));
    }

    pub fn redraw(&self) {
        self.update(|_| {});
    }

    pub fn close(&self) {
        self.update(|state| state.closed = true);
    }

    pub fn wait(&self, seen: u64) -> Option<(u64, Arc<Frame>)> {
        let guard = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = self
            .changed
            .wait_while(guard, |state| !state.closed && (state.version == seen || state.frame.is_none()))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.closed {
            return None;
        }
        state.frame.clone().map(|frame| (state.version, frame))
    }
}

#[derive(Default)]
pub struct Shared {
    stopped: AtomicBool,
    error: Mutex<Option<String>>,
    video: Mutex<Option<(u32, u32)>>,
}

impl Shared {
    pub fn fail(&self, message: String) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.error.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    pub fn set_video(&self, size: (u32, u32)) {
        *self.video.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(size);
    }

    pub fn video(&self) -> Option<(u32, u32)> {
        *self.video.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn frame() -> Frame {
        Frame { width: 1, height: 1, rgb: vec![0, 0, 0] }
    }

    #[test]
    fn wait_returns_latest_frame_after_publish() {
        let slot = Arc::new(Slot::default());
        let waiter = {
            let slot = Arc::clone(&slot);
            thread::spawn(move || slot.wait(0).map(|(version, _)| version))
        };
        slot.publish(frame());
        assert_eq!(waiter.join().unwrap(), Some(1));
    }

    #[test]
    fn redraw_without_frame_keeps_waiting_until_close() {
        let slot = Arc::new(Slot::default());
        slot.redraw();
        let waiter = {
            let slot = Arc::clone(&slot);
            thread::spawn(move || slot.wait(0).is_none())
        };
        slot.close();
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn failures_after_a_requested_stop_are_ignored() {
        let shared = Shared::default();
        shared.stop();
        shared.fail("socket closed".into());
        assert_eq!(shared.error(), None);
    }

    #[test]
    fn first_failure_wins() {
        let shared = Shared::default();
        shared.fail("first".into());
        shared.fail("second".into());
        assert_eq!(shared.error(), Some("first".into()));
        assert!(shared.stopped());
    }
}
