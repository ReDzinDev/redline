use std::time::{Duration, Instant};

pub const BLUR_DISMISS_GRACE: Duration = Duration::from_millis(350);

/// High-level lifecycle phase of the pre-created inline popup window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PopupPhase {
    #[default]
    Hidden,
    Capturing,
    Visible,
    Minimized,
}

/// Consolidated state machine for popup visibility, focus grace period, minimize/restore,
/// progress tracking, and deferred resize while iconic.
#[derive(Debug, Default)]
pub struct PopupLifecycle {
    phase: PopupPhase,
    has_progress: bool,
    pending_expand: Option<bool>,
    activated_at: Option<Instant>,
}

/// What a blur event should do after passing focus/taskbar guards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurAction {
    Ignore,
    /// Visible popup still inside its activation grace window: re-check after this delay.
    Defer(Duration),
    Minimize,
    Dismiss,
}

impl PopupLifecycle {
    #[cfg(test)]
    pub fn phase(&self) -> PopupPhase {
        self.phase
    }

    pub fn is_visible(&self) -> bool {
        matches!(self.phase, PopupPhase::Capturing | PopupPhase::Visible)
    }

    pub fn is_capturing(&self) -> bool {
        self.phase == PopupPhase::Capturing
    }

    pub fn is_minimized(&self) -> bool {
        self.phase == PopupPhase::Minimized
    }

    pub fn is_hidden(&self) -> bool {
        self.phase == PopupPhase::Hidden
    }

    pub fn begin_capture(&mut self) {
        self.phase = PopupPhase::Capturing;
        self.has_progress = false;
        self.pending_expand = None;
        self.activated_at = None;
    }

    /// Returns false (leaving the phase untouched) when the popup is no longer Capturing, e.g. a
    /// hotkey hid it or a newer session replaced it while capture was finishing.
    pub fn activate_after_capture(&mut self, now: Instant) -> bool {
        if self.phase == PopupPhase::Capturing {
            self.phase = PopupPhase::Visible;
            self.activated_at = Some(now);
            true
        } else {
            false
        }
    }

    /// Shows a notice only if the popup is currently hidden. Returns false (leaving the phase
    /// untouched) when another session has already started showing/capturing the popup, so a
    /// failed-accept recovery cannot steal focus from a new hotkey session.
    pub fn reshow_for_notice(&mut self, now: Instant) -> bool {
        if self.phase != PopupPhase::Hidden {
            return false;
        }
        self.phase = PopupPhase::Visible;
        self.has_progress = false;
        self.activated_at = Some(now);
        true
    }

    pub fn mark_minimized(&mut self) {
        self.phase = PopupPhase::Minimized;
    }

    pub fn restore_from_minimized(&mut self, now: Instant) -> Option<bool> {
        self.phase = PopupPhase::Visible;
        self.activated_at = Some(now);
        self.pending_expand.take()
    }

    /// Handles an OS-level focus or non-zero resize event (e.g. clicking the taskbar button).
    /// Returns `Some(pending_expand)` when transitioning out of `Minimized` or applying a queued resize.
    pub fn on_os_restored(&mut self, now: Instant) -> Option<Option<bool>> {
        let was_minimized = self.phase == PopupPhase::Minimized;
        let pending = self.pending_expand.take();
        if was_minimized || pending.is_some() {
            self.phase = PopupPhase::Visible;
            self.activated_at = Some(now);
            Some(pending)
        } else {
            None
        }
    }

    pub fn hide(&mut self) {
        self.phase = PopupPhase::Hidden;
        self.has_progress = false;
        self.pending_expand = None;
        self.activated_at = None;
    }

    pub fn set_has_progress(&mut self, has_progress: bool) {
        if self.phase != PopupPhase::Hidden {
            self.has_progress = has_progress;
        }
    }

    pub fn queue_pending_expand(&mut self, expanded: bool) {
        self.pending_expand = Some(expanded);
    }

    pub fn touch_activated(&mut self, now: Instant) {
        self.activated_at = Some(now);
    }

    pub fn can_start_drag(&self) -> bool {
        self.phase == PopupPhase::Visible
    }

    pub fn can_minimize_manually(&self, has_active_capture: bool) -> bool {
        self.phase == PopupPhase::Visible && has_active_capture
    }

    pub fn blur_action(&self, has_active_capture: bool, now: Instant) -> BlurAction {
        if self.phase != PopupPhase::Visible {
            return BlurAction::Ignore;
        }
        if let Some(at) = self.activated_at {
            let elapsed = now.saturating_duration_since(at);
            if elapsed < BLUR_DISMISS_GRACE {
                return BlurAction::Defer(BLUR_DISMISS_GRACE.saturating_sub(elapsed));
            }
        }
        if has_active_capture && self.has_progress {
            BlurAction::Minimize
        } else {
            BlurAction::Dismiss
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_ignores_hidden_capturing_minimized_and_grace_period() {
        let t0 = Instant::now();
        let mut lc = PopupLifecycle::default();
        assert_eq!(lc.blur_action(true, t0), BlurAction::Ignore);

        lc.begin_capture();
        assert!(lc.is_visible());
        assert!(lc.is_capturing());
        assert_eq!(lc.blur_action(true, t0), BlurAction::Ignore);

        lc.activate_after_capture(t0);
        assert_eq!(lc.phase(), PopupPhase::Visible);
        assert_eq!(
            lc.blur_action(true, t0 + Duration::from_millis(100)),
            BlurAction::Defer(Duration::from_millis(250))
        );
        assert_eq!(
            lc.blur_action(true, t0 + Duration::from_millis(349)),
            BlurAction::Defer(Duration::from_millis(1))
        );

        // Without progress, blur dismisses cleanly instead of leaving an orphaned taskbar tab.
        assert_eq!(
            lc.blur_action(true, t0 + BLUR_DISMISS_GRACE),
            BlurAction::Dismiss
        );

        // With progress and an active capture, blur minimizes to preserve work.
        lc.set_has_progress(true);
        assert_eq!(
            lc.blur_action(true, t0 + BLUR_DISMISS_GRACE),
            BlurAction::Minimize
        );
        // Without an active capture (e.g. notice), blur still dismisses.
        assert_eq!(
            lc.blur_action(false, t0 + BLUR_DISMISS_GRACE),
            BlurAction::Dismiss
        );

        lc.mark_minimized();
        assert!(lc.is_minimized());
        assert!(!lc.is_visible());
        assert_eq!(
            lc.blur_action(true, t0 + Duration::from_secs(5)),
            BlurAction::Ignore
        );
    }

    #[test]
    fn blur_inside_grace_defers_then_minimizes_with_progress_once_grace_ends() {
        let t0 = Instant::now();
        let mut lc = PopupLifecycle::default();
        lc.begin_capture();
        lc.activate_after_capture(t0);
        lc.set_has_progress(true);

        assert_eq!(
            lc.blur_action(true, t0 + Duration::from_millis(100)),
            BlurAction::Defer(Duration::from_millis(250))
        );
        assert_eq!(
            lc.blur_action(
                true,
                t0 + Duration::from_millis(100) + Duration::from_millis(250)
            ),
            BlurAction::Minimize
        );
        // A deferred blur does not change lifecycle state; it only re-checks later.
        assert_eq!(lc.phase(), PopupPhase::Visible);
    }

    #[test]
    fn reshow_for_notice_is_ignored_unless_popup_is_hidden() {
        let t0 = Instant::now();
        let mut lc = PopupLifecycle::default();
        assert!(lc.is_hidden());
        assert!(lc.reshow_for_notice(t0));
        assert!(lc.is_visible());

        // Capturing or already-visible popup must not be hijacked by a stale notice recovery.
        lc.begin_capture();
        assert!(!lc.reshow_for_notice(t0 + Duration::from_millis(1)));
        assert!(lc.is_capturing());
        lc.activate_after_capture(t0 + Duration::from_millis(2));
        assert!(!lc.reshow_for_notice(t0 + Duration::from_millis(3)));
        assert!(!lc.is_minimized());

        lc.hide();
        assert!(lc.reshow_for_notice(t0 + Duration::from_millis(4)));
        assert!(lc.is_visible());
    }

    #[test]
    fn restore_replays_pending_expand_and_resets_grace_timer() {
        let t0 = Instant::now();
        let mut lc = PopupLifecycle::default();
        lc.begin_capture();
        lc.activate_after_capture(t0);
        lc.set_has_progress(true);
        lc.mark_minimized();
        lc.queue_pending_expand(true);

        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(lc.on_os_restored(t1), Some(Some(true)));
        assert_eq!(lc.phase(), PopupPhase::Visible);
        assert_eq!(
            lc.blur_action(true, t1 + Duration::from_millis(50)),
            BlurAction::Defer(Duration::from_millis(300))
        );
        assert_eq!(
            lc.blur_action(true, t1 + BLUR_DISMISS_GRACE),
            BlurAction::Minimize
        );
        assert_eq!(lc.on_os_restored(t1), None);

        lc.hide();
        assert_eq!(lc.phase(), PopupPhase::Hidden);
        assert!(!lc.can_start_drag());
        // A stale capture finishing after hide must not reactivate the popup.
        assert!(!lc.activate_after_capture(t1));
        assert!(lc.is_hidden());
    }
}
