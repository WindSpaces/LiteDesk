use litedesk_protocol::GamepadState;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tracing::{debug, info, warn};

/// Rumble feedback event emitted by Windows games to a virtual Xbox 360 pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RumbleEvent {
    pub pad_index: u8,
    pub large_motor: u8,
    pub small_motor: u8,
}

#[cfg(windows)]
mod platform {
    use super::*;
    use vigem_rust::{Client, Ready, TargetHandle, X360Button, X360Report, Xbox360};

    pub struct PlatformGamepadState {
        client: Option<Client>,
        pads: HashMap<u8, TargetHandle<Xbox360, Ready>>,
    }

    impl PlatformGamepadState {
        pub fn new() -> (Self, bool) {
            match Client::connect() {
                Ok(client) => {
                    info!("ViGEmBus driver detected — native virtual Xbox 360 gamepad enabled");
                    (
                        Self {
                            client: Some(client),
                            pads: HashMap::new(),
                        },
                        true,
                    )
                }
                Err(err) => {
                    info!(
                        error = %err,
                        "ViGEmBus driver not detected — gamepad will use universal keyboard/mouse mapping mode"
                    );
                    (
                        Self {
                            client: None,
                            pads: HashMap::new(),
                        },
                        false,
                    )
                }
            }
        }

        fn ensure_pad(
            &mut self,
            pad_index: u8,
            rumble_tx: &broadcast::Sender<RumbleEvent>,
        ) -> Option<&TargetHandle<Xbox360, Ready>> {
            let idx = pad_index.min(3);
            if !self.pads.contains_key(&idx) {
                let client = self.client.as_ref()?;
                let pad = match client
                    .new_x360_target()
                    .plug()
                    .and_then(|p| p.wait_for_ready())
                {
                    Ok(p) => p,
                    Err(err) => {
                        warn!(pad_index = idx, error = %err, "Failed to plug virtual Xbox 360 pad");
                        return None;
                    }
                };
                match pad.register_notification() {
                    Ok(rx) => {
                        let tx = rumble_tx.clone();
                        let _ = std::thread::Builder::new()
                            .name(format!("litedesk-rumble-{}", idx))
                            .spawn(move || {
                                while let Ok(n) = rx.recv() {
                                    let _ = tx.send(RumbleEvent {
                                        pad_index: idx,
                                        large_motor: n.large_motor,
                                        small_motor: n.small_motor,
                                    });
                                }
                            });
                    }
                    Err(err) => {
                        debug!(pad_index = idx, error = %err, "Rumble notification registration skipped");
                    }
                }
                info!(pad_index = idx, "Plugged virtual Xbox 360 gamepad via ViGEmBus");
                self.pads.insert(idx, pad);
            }
            self.pads.get(&idx)
        }

        pub fn update(
            &mut self,
            state: GamepadState,
            rumble_tx: &broadcast::Sender<RumbleEvent>,
        ) -> bool {
            let idx = state.pad_index.min(3);
            // Don't spawn a new virtual controller on all-zero idle/reset packets if none is plugged yet.
            let is_neutral = state.buttons == 0
                && state.lt == 0
                && state.rt == 0
                && state.lx == 0
                && state.ly == 0
                && state.rx == 0
                && state.ry == 0;
            if is_neutral && !self.pads.contains_key(&idx) {
                return self.client.is_some();
            }

            let Some(pad) = self.ensure_pad(idx, rumble_tx) else {
                return false;
            };
            let report = X360Report {
                buttons: X360Button::from_bits_truncate(state.buttons),
                left_trigger: state.lt,
                right_trigger: state.rt,
                thumb_lx: state.lx,
                thumb_ly: state.ly,
                thumb_rx: state.rx,
                thumb_ry: state.ry,
            };
            if let Err(err) = pad.update(&report) {
                debug!(pad_index = idx, error = %err, "Failed to submit Xbox 360 report");
                return false;
            }
            true
        }

        pub fn neutral_all(&mut self) {
            let neutral = X360Report::default();
            for pad in self.pads.values() {
                let _ = pad.update(&neutral);
            }
        }

        pub fn unplug_all(&mut self) {
            if !self.pads.is_empty() {
                self.neutral_all();
                let count = self.pads.len();
                self.pads.clear();
                info!(count, "Unplugged virtual Xbox 360 gamepad(s)");
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub struct PlatformGamepadState;

    impl PlatformGamepadState {
        pub fn new() -> (Self, bool) {
            (Self, false)
        }
        pub fn update(
            &mut self,
            _state: GamepadState,
            _rumble_tx: &broadcast::Sender<RumbleEvent>,
        ) -> bool {
            false
        }
        pub fn neutral_all(&mut self) {}
        pub fn unplug_all(&mut self) {}
    }
}

/// Thread-safe manager for virtual Xbox 360 controllers (up to 4 pads) backed by ViGEmBus on Windows.
/// Degrades gracefully with `is_available() == false` if ViGEmBus is not installed.
#[derive(Clone)]
pub struct VirtualGamepadHub {
    inner: Arc<Mutex<platform::PlatformGamepadState>>,
    available: Arc<AtomicBool>,
    rumble_tx: broadcast::Sender<RumbleEvent>,
}

impl VirtualGamepadHub {
    pub fn new() -> Self {
        let (state, avail) = platform::PlatformGamepadState::new();
        let (rumble_tx, _) = broadcast::channel(32);
        Self {
            inner: Arc::new(Mutex::new(state)),
            available: Arc::new(AtomicBool::new(avail)),
            rumble_tx,
        }
    }

    #[cfg(test)]
    pub fn disabled_for_test() -> Self {
        let (rumble_tx, _) = broadcast::channel(8);
        #[cfg(windows)]
        let (state, _) = (
            {
                let (mut s, _) = platform::PlatformGamepadState::new();
                s.unplug_all();
                s
            },
            false,
        );
        #[cfg(not(windows))]
        let (state, _) = platform::PlatformGamepadState::new();
        Self {
            inner: Arc::new(Mutex::new(state)),
            available: Arc::new(AtomicBool::new(false)),
            rumble_tx,
        }
    }

    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::Acquire)
    }

    pub fn subscribe_rumble(&self) -> broadcast::Receiver<RumbleEvent> {
        self.rumble_tx.subscribe()
    }

    pub fn update(&self, state: GamepadState) -> bool {
        if !self.is_available() {
            return false;
        }
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        guard.update(state, &self.rumble_tx)
    }

    pub fn neutral_all(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.neutral_all();
        }
    }

    pub fn unplug_all(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.unplug_all();
        }
    }
}
