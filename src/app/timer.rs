use std::time::{Duration, Instant};

use super::App;
use crate::audio::State;

const FADE_DURATION: Duration = Duration::from_secs(3);
const BREAK_DURATION: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimerPreset {
    #[default]
    Off,
    Minutes15,
    Minutes25,
    Minutes45,
    Minutes60,
    EndOfTrack,
    FocusCycle,
}

impl TimerPreset {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Minutes15,
            Self::Minutes15 => Self::Minutes25,
            Self::Minutes25 => Self::Minutes45,
            Self::Minutes45 => Self::Minutes60,
            Self::Minutes60 => Self::EndOfTrack,
            Self::EndOfTrack => Self::FocusCycle,
            Self::FocusCycle => Self::Off,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::Off => Self::FocusCycle,
            Self::Minutes15 => Self::Off,
            Self::Minutes25 => Self::Minutes15,
            Self::Minutes45 => Self::Minutes25,
            Self::Minutes60 => Self::Minutes45,
            Self::EndOfTrack => Self::Minutes60,
            Self::FocusCycle => Self::EndOfTrack,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Minutes15 => "15 min",
            Self::Minutes25 => "25 min",
            Self::Minutes45 => "45 min",
            Self::Minutes60 => "60 min",
            Self::EndOfTrack => "End of Track",
            Self::FocusCycle => "Pomodoro (25/5)",
        }
    }

    pub const fn duration(self) -> Option<Duration> {
        match self {
            Self::Off | Self::EndOfTrack => None,
            Self::Minutes15 => Some(Duration::from_secs(15 * 60)),
            Self::Minutes25 | Self::FocusCycle => Some(Duration::from_secs(25 * 60)),
            Self::Minutes45 => Some(Duration::from_secs(45 * 60)),
            Self::Minutes60 => Some(Duration::from_secs(60 * 60)),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum TimerPhase {
    #[default]
    Off,
    Countdown {
        ends_at: Instant,
    },
    EndOfTrack,
    Fading {
        started_at: Instant,
        duration: Duration,
        pre_fade_gain: f32,
        start_break: bool,
    },
    Break {
        ends_at: Instant,
    },
}

#[derive(Debug, Default)]
pub struct TimerStep {
    pub changed: bool,
    pub set_gain: Option<f32>,
    pub pause: bool,
    pub message: Option<&'static str>,
    pub alert: Option<(&'static str, &'static str)>,
}

#[derive(Debug, Default)]
pub struct SleepTimer {
    pub preset: TimerPreset,
    pub phase: TimerPhase,
    saved_gain: Option<f32>,
    last_badge_sec: Option<u64>,
}

impl SleepTimer {
    pub const fn is_active(&self) -> bool {
        !matches!(self.phase, TimerPhase::Off)
    }

    pub const fn is_fading(&self) -> bool {
        matches!(self.phase, TimerPhase::Fading { .. })
    }

    pub const fn is_end_of_track(&self) -> bool {
        matches!(self.phase, TimerPhase::EndOfTrack)
    }

    pub fn preserved_gain(&self) -> Option<f32> {
        match self.phase {
            TimerPhase::Fading { pre_fade_gain, .. } => Some(pre_fade_gain),
            _ => self.saved_gain,
        }
    }

    pub fn take_saved_gain(&mut self) -> Option<f32> {
        self.saved_gain.take()
    }

    /// Sets the active timer preset, returning any pre-fade gain that should be restored.
    pub fn set_preset(&mut self, preset: TimerPreset, now: Instant) -> Option<f32> {
        let restore = match self.phase {
            TimerPhase::Fading { pre_fade_gain, .. } => Some(pre_fade_gain),
            _ => self.saved_gain.take(),
        };
        self.saved_gain = None;
        self.preset = preset;
        self.last_badge_sec = None;
        self.phase = if let Some(dur) = preset.duration() {
            TimerPhase::Countdown { ends_at: now + dur }
        } else if preset == TimerPreset::EndOfTrack {
            TimerPhase::EndOfTrack
        } else {
            TimerPhase::Off
        };
        restore
    }

    pub fn cancel_fade(&mut self) {
        if matches!(self.phase, TimerPhase::Fading { .. }) {
            self.phase = TimerPhase::Off;
            self.preset = TimerPreset::Off;
            self.last_badge_sec = None;
        }
        self.saved_gain = None;
    }

    pub fn badge(&self, now: Instant) -> Option<(String, bool)> {
        match self.phase {
            TimerPhase::Off => None,
            TimerPhase::EndOfTrack => Some(("TMR TRACK".to_owned(), false)),
            TimerPhase::Countdown { ends_at } => {
                let secs = ends_at.saturating_duration_since(now).as_secs();
                let prefix = if self.preset == TimerPreset::FocusCycle {
                    "FOCUS"
                } else {
                    "TMR"
                };
                Some((format!("{prefix} {:02}:{:02}", secs / 60, secs % 60), false))
            }
            TimerPhase::Fading {
                started_at,
                duration,
                ..
            } => {
                let elapsed = now.saturating_duration_since(started_at);
                let rem = duration.saturating_sub(elapsed).as_secs();
                Some((format!("FADING {rem:02}s"), true))
            }
            TimerPhase::Break { ends_at } => {
                let secs = ends_at.saturating_duration_since(now).as_secs();
                Some((format!("BREAK {:02}:{:02}", secs / 60, secs % 60), false))
            }
        }
    }

    pub fn advance(&mut self, now: Instant, playing: bool, current_gain: f32) -> TimerStep {
        match self.phase {
            TimerPhase::Off | TimerPhase::EndOfTrack => TimerStep::default(),
            TimerPhase::Countdown { ends_at } => {
                if now >= ends_at {
                    let start_break = self.preset == TimerPreset::FocusCycle;
                    self.last_badge_sec = None;
                    if playing {
                        self.phase = TimerPhase::Fading {
                            started_at: now,
                            duration: FADE_DURATION,
                            pre_fade_gain: current_gain.clamp(0.0, 1.0),
                            start_break,
                        };
                        TimerStep {
                            changed: true,
                            set_gain: None,
                            pause: false,
                            message: Some("Timer fading out..."),
                            alert: None,
                        }
                    } else if start_break {
                        self.phase = TimerPhase::Break {
                            ends_at: now + BREAK_DURATION,
                        };
                        TimerStep {
                            changed: true,
                            set_gain: None,
                            pause: false,
                            message: Some("Focus session complete — 5m break"),
                            alert: Some(("ModTrak", "Focus session complete — 5m break")),
                        }
                    } else {
                        self.phase = TimerPhase::Off;
                        self.preset = TimerPreset::Off;
                        TimerStep {
                            changed: true,
                            set_gain: None,
                            pause: false,
                            message: Some("Sleep timer complete"),
                            alert: Some(("ModTrak", "Sleep timer complete")),
                        }
                    }
                } else {
                    let sec = ends_at.saturating_duration_since(now).as_secs();
                    let changed = self.last_badge_sec != Some(sec);
                    self.last_badge_sec = Some(sec);
                    TimerStep {
                        changed,
                        ..TimerStep::default()
                    }
                }
            }
            TimerPhase::Fading {
                started_at,
                duration,
                pre_fade_gain,
                start_break,
            } => {
                let elapsed = now.saturating_duration_since(started_at);
                let total = duration.as_secs_f32().max(0.001);
                let t = (elapsed.as_secs_f32() / total).clamp(0.0, 1.0);
                if t >= 1.0 {
                    self.saved_gain = Some(pre_fade_gain);
                    self.last_badge_sec = None;
                    if start_break {
                        self.phase = TimerPhase::Break {
                            ends_at: now + BREAK_DURATION,
                        };
                        TimerStep {
                            changed: true,
                            set_gain: Some(0.0),
                            pause: true,
                            message: Some("Focus session complete — 5m break"),
                            alert: Some(("ModTrak", "Focus session complete — 5m break")),
                        }
                    } else {
                        self.phase = TimerPhase::Off;
                        self.preset = TimerPreset::Off;
                        TimerStep {
                            changed: true,
                            set_gain: Some(0.0),
                            pause: true,
                            message: Some("Sleep timer complete"),
                            alert: Some(("ModTrak", "Sleep timer complete")),
                        }
                    }
                } else {
                    let gain = (pre_fade_gain * (1.0 - t)).clamp(0.0, 1.0);
                    TimerStep {
                        changed: true,
                        set_gain: Some(gain),
                        pause: false,
                        message: None,
                        alert: None,
                    }
                }
            }
            TimerPhase::Break { ends_at } => {
                if now >= ends_at {
                    self.phase = TimerPhase::Off;
                    self.preset = TimerPreset::Off;
                    self.last_badge_sec = None;
                    TimerStep {
                        changed: true,
                        set_gain: None,
                        pause: false,
                        message: Some("Break complete"),
                        alert: Some(("ModTrak", "Break complete — ready to resume")),
                    }
                } else {
                    let sec = ends_at.saturating_duration_since(now).as_secs();
                    let changed = self.last_badge_sec != Some(sec);
                    self.last_badge_sec = Some(sec);
                    TimerStep {
                        changed,
                        ..TimerStep::default()
                    }
                }
            }
        }
    }
}

impl App {
    pub fn set_timer_preset(&mut self, preset: TimerPreset) {
        if let Some(gain) = self.sleep_timer.set_preset(preset, Instant::now())
            && let Some(controller) = &mut self.controller
        {
            controller.set_gain(gain);
        }
        self.message = match preset {
            TimerPreset::Off => "Sleep / Focus timer off".to_owned(),
            _ => format!("Timer set: {}", preset.label()),
        };
    }

    pub fn step_timer_preset(&mut self, forward: bool) {
        let next = if forward {
            self.sleep_timer.preset.next()
        } else {
            self.sleep_timer.preset.prev()
        };
        self.set_timer_preset(next);
    }

    pub fn tick_timer_at(&mut self, now: Instant) -> bool {
        let (playing, gain) = self
            .controller
            .as_ref()
            .map(|c| {
                let snap = c.current();
                (matches!(snap.state, State::Playing), snap.gain)
            })
            .unwrap_or((false, 1.0));
        let step = self.sleep_timer.advance(now, playing, gain);
        if let Some(next_gain) = step.set_gain
            && let Some(controller) = &mut self.controller
        {
            controller.set_gain(next_gain);
        }
        if step.pause {
            self.pause();
        }
        if let Some(msg) = step.message {
            self.message = msg.to_owned();
        }
        if let Some((title, body)) = step.alert {
            self.trigger_immediate_alert(title, body);
        }
        step.changed
    }
}
