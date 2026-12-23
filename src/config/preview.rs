//! Decoupled UI state snapshot for live visual editing & multi-state previews.
//!
//! When `active` is `false` (default runtime mode), components read real Windows
//! state. When `active` is `true` (e.g. launched with `--preview`), renderers can
//! simulate dock/island states, active media playback, timer, and calendar events
//! without invoking external Windows APIs.

use std::sync::{OnceLock, RwLock};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewState {
    pub active: bool,
    pub dock_expanded: bool,
    pub island_expanded: bool,
    pub music_playing: bool,
    pub timer_active: bool,
    pub calendar_event: bool,
    pub weather_loaded: bool,
}

impl PreviewState {
    /// Rich preset showing key visual surfaces at once for theme tuning.
    pub const fn sample() -> Self {
        Self {
            active: true,
            dock_expanded: true,
            island_expanded: true,
            music_playing: true,
            timer_active: true,
            calendar_event: true,
            weather_loaded: false,
        }
    }

    /// Detects `--preview` from process command-line arguments.
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if args.into_iter().any(|a| a.as_ref() == "--preview") {
            Self::sample()
        } else {
            Self::default()
        }
    }
}

static STATE: OnceLock<RwLock<PreviewState>> = OnceLock::new();

fn holder() -> &'static RwLock<PreviewState> {
    STATE.get_or_init(|| RwLock::new(PreviewState::default()))
}

pub fn get() -> PreviewState {
    holder().read().map(|s| *s).unwrap_or_default()
}

pub fn set(state: PreviewState) {
    if let Ok(mut s) = holder().write() {
        *s = state;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_inactive() {
        let s = PreviewState::default();
        assert!(!s.active);
        assert!(!s.music_playing);
    }

    #[test]
    fn detects_preview_cli_flag() {
        let s = PreviewState::from_args(["aurari-dock.exe", "--preview"]);
        assert!(s.active);
        assert!(s.island_expanded);
        assert!(s.dock_expanded);
        assert!(s.music_playing);
        assert!(s.timer_active);
        assert!(s.calendar_event);
    }
}
