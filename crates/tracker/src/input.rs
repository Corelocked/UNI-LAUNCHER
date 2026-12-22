//! "When did the user last do something?" for AFK detection.
//!
//! Windows: keyboard/mouse via `GetLastInputInfo` (system-wide), plus XInput
//! controllers, which `GetLastInputInfo` does not see. Controller activity is
//! button changes, trigger movement, or a stick held outside its dead zone
//! (so a drifting stick inside the dead zone does not keep a session "active").
//! Elsewhere idle detection is unavailable and all time counts as active.

#[derive(Default)]
pub struct InputMonitor {
    #[cfg(windows)]
    pads: [Option<PadState>; 4],
    #[cfg(windows)]
    pad_seen_at: Option<i64>,
    #[cfg(windows)]
    probe: u32,
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct PadState {
    buttons: u16,
    lt: u8,
    rt: u8,
    sticks_deflected: bool,
}

impl InputMonitor {
    /// Unix time of the most recent user input, or `None` if unknown on this OS.
    #[cfg(windows)]
    pub fn last_input_at(&mut self, now: i64) -> Option<i64> {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

        let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: plain FFI calls with a correctly sized struct.
        let keyboard_mouse = unsafe {
            (GetLastInputInfo(&mut info) != 0).then(|| {
                let idle_ms = GetTickCount().wrapping_sub(info.dwTime);
                now - i64::from(idle_ms / 1000)
            })
        };
        self.poll_pads(now);
        match (keyboard_mouse, self.pad_seen_at) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    #[cfg(not(windows))]
    pub fn last_input_at(&mut self, _now: i64) -> Option<i64> {
        None
    }

    #[cfg(windows)]
    fn poll_pads(&mut self, now: i64) {
        use windows_sys::Win32::UI::Input::XboxController::{
            XINPUT_GAMEPAD_LEFT_THUMB_DEADZONE, XINPUT_GAMEPAD_RIGHT_THUMB_DEADZONE, XINPUT_STATE, XInputGetState,
        };
        const ERROR_SUCCESS: u32 = 0;
        self.probe = self.probe.wrapping_add(1);
        for (i, slot) in self.pads.iter_mut().enumerate() {
            // Querying empty slots is comparatively slow; re-probe them occasionally.
            if slot.is_none() && self.probe % 6 != 1 {
                continue;
            }
            // SAFETY: XINPUT_STATE is plain data; the API fills it in.
            let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
            if unsafe { XInputGetState(i as u32, &mut state) } != ERROR_SUCCESS {
                *slot = None;
                continue;
            }
            let g = state.Gamepad;
            let out = |x: i16, y: i16, dz: i16| {
                let (x, y, dz) = (i32::from(x), i32::from(y), i32::from(dz));
                x * x + y * y > dz * dz
            };
            let now_state = PadState {
                buttons: g.wButtons,
                lt: g.bLeftTrigger / 32,
                rt: g.bRightTrigger / 32,
                sticks_deflected: out(g.sThumbLX, g.sThumbLY, XINPUT_GAMEPAD_LEFT_THUMB_DEADZONE as i16)
                    || out(g.sThumbRX, g.sThumbRY, XINPUT_GAMEPAD_RIGHT_THUMB_DEADZONE as i16),
            };
            let changed = slot.is_some_and(|prev| prev != now_state);
            if changed || now_state.sticks_deflected || now_state.buttons != 0 {
                self.pad_seen_at = Some(now);
            }
            *slot = Some(now_state);
        }
    }
}
