//! Time-based tab transitions. Only one page owns input and widget state at a time.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct TabFrame<T> {
    pub page: T,
    pub opacity: f32,
    pub offset_y: f32,
    pub active: bool,
    pub interactive: bool,
}

#[derive(Clone, Copy)]
enum Phase {
    Rest,
    Entering { at: f64, opacity: f32, offset: f32 },
}

pub struct TabTransition<T> {
    page: T,
    phase: Phase,
}

// KuroLauncher's native fallback: 480 ms, y=6, opacity 0.92, CSS ease.
const ENTER: f64 = 0.48;

impl<T: Copy + PartialEq> TabTransition<T> {
    pub fn new(page: T) -> Self {
        Self {
            page,
            phase: Phase::Rest,
        }
    }

    pub fn finish(&mut self) {
        self.phase = Phase::Rest;
    }

    pub fn select(&mut self, page: T, now: f64, animate: bool) {
        let current = self.frame(now, animate);
        if self.page == page {
            return;
        }
        self.page = page;
        if !animate {
            self.finish();
        } else {
            // Mount the destination immediately, as in KuroLauncher. Rapid
            // selections retain the current motion instead of flashing to zero.
            self.phase = Phase::Entering {
                at: now,
                opacity: if current.active {
                    current.opacity
                } else {
                    0.92
                },
                offset: if current.active {
                    current.offset_y
                } else {
                    6.0
                },
            };
        }
    }

    pub fn frame(&mut self, now: f64, animate: bool) -> TabFrame<T> {
        if !animate {
            self.finish();
        }
        if let Phase::Entering { at, .. } = self.phase
            && now >= at + ENTER
        {
            self.phase = Phase::Rest;
        }
        let (opacity, offset_y, interactive) = match self.phase {
            Phase::Rest => (1.0, 0.0, true),
            Phase::Entering {
                at,
                opacity,
                offset,
            } => {
                let t = ease((now - at) / ENTER);
                // Let hit-testing catch up to the new page before accepting a click.
                (
                    opacity + (1.0 - opacity) * t,
                    offset * (1.0 - t),
                    now - at >= 0.05,
                )
            }
        };
        TabFrame {
            page: self.page,
            opacity,
            offset_y,
            active: !matches!(self.phase, Phase::Rest),
            interactive,
        }
    }
}

pub fn ease(t: f64) -> f32 {
    let x = t.clamp(0.0, 1.0) as f32;
    if x == 0.0 || x == 1.0 {
        return x;
    }
    // Invert the Bezier x axis; treating elapsed time as its parameter would
    // produce a different curve from the reference CSS/Framer transition.
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..14 {
        let u = (low + high) * 0.5;
        let v = 1.0 - u;
        let curve_x = 3.0 * v * v * u * 0.25 + 3.0 * v * u * u * 0.25 + u * u * u;
        if curve_x < x {
            low = u;
        } else {
            high = u;
        }
    }
    let u = (low + high) * 0.5;
    let v = 1.0 - u;
    3.0 * v * v * u * 0.1 + 3.0 * v * u * u + u * u * u
}

/// Follow Windows' accessibility setting, including changes while settings are open.
pub struct AnimationPreference {
    enabled: bool,
    checked: Instant,
}
impl Default for AnimationPreference {
    fn default() -> Self {
        Self {
            enabled: system_animations(),
            checked: Instant::now(),
        }
    }
}
impl AnimationPreference {
    pub fn enabled(&mut self) -> bool {
        if self.checked.elapsed() >= Duration::from_secs(1) {
            self.enabled = system_animations();
            self.checked = Instant::now();
        }
        self.enabled
    }
}
fn system_animations() -> bool {
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
        },
        core::BOOL,
    };
    let mut enabled = BOOL(1);
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_err()
            || enabled.as_bool()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_switches_do_not_flash_or_starve_the_latest_page() {
        let mut tabs = TabTransition::new(0);
        tabs.select(1, 0.0, true);
        let before = tabs.frame(0.03, true);
        tabs.select(2, 0.03, true);
        let after = tabs.frame(0.03, true);
        assert_eq!(before.opacity, after.opacity);
        assert_eq!(before.offset_y, after.offset_y);
        assert!(!after.interactive);
        assert_eq!(tabs.frame(0.071, true).page, 2);
        let before = tabs.frame(0.12, true);
        tabs.select(3, 0.12, true);
        let after = tabs.frame(0.12, true);
        assert_eq!(before.opacity, after.opacity);
        assert_eq!(before.offset_y, after.offset_y);
        let final_frame = tabs.frame(0.7, true);
        assert_eq!(final_frame.page, 3);
        assert!(!final_frame.active);
        assert!(final_frame.interactive);
        assert_eq!(final_frame.opacity, 1.0);
        assert_eq!(final_frame.offset_y, 0.0);
    }

    #[test]
    fn reversing_and_disabling_motion_preserve_the_destination() {
        let mut tabs = TabTransition::new(0);
        tabs.select(1, 10.0, true);
        let before = tabs.frame(10.035, true);
        tabs.select(0, 10.035, true);
        let after = tabs.frame(10.035, true);
        assert_eq!(before.opacity, after.opacity);
        assert_eq!(before.offset_y, after.offset_y);
        assert_eq!(tabs.frame(10.3, true).page, 0);
        tabs.select(3, 10.4, true);
        let frame = tabs.frame(10.42, false);
        assert_eq!(frame.page, 3);
        assert_eq!(frame.opacity, 1.0);
        assert!(!frame.active);
        tabs.select(2, 10.5, false);
        assert_eq!(tabs.frame(10.5, false).page, 2);
    }

    #[test]
    fn duration_is_independent_of_frame_rate_and_long_frames_settle() {
        for hz in [30, 60, 144, 240] {
            let mut tabs = TabTransition::new(0);
            tabs.select(1, 0.0, true);
            for i in 0..hz {
                let frame = tabs.frame(i as f64 / hz as f64, true);
                assert!((0.0..=1.0).contains(&frame.opacity));
                assert!(frame.offset_y.is_finite());
                if i as f64 / hz as f64 > ENTER {
                    assert!(!frame.active);
                    assert_eq!(frame.page, 1);
                }
            }
            tabs.select(2, 1.0, true);
            let frame = tabs.frame(5.0, true);
            assert_eq!(frame.page, 2);
            assert!(frame.interactive && !frame.active);
        }
    }
}
