use gpui::{App, Window};
use std::time::{Duration, Instant};

const SELECTION_DURATION: Duration = Duration::from_millis(180);

#[derive(Clone, Copy, Debug)]
struct SelectionTransition {
    from: f32,
    selected: bool,
    started: Instant,
}

impl SelectionTransition {
    fn settled(selected: bool, now: Instant) -> Self {
        Self {
            from: if selected { 1.0 } else { 0.0 },
            selected,
            started: now,
        }
    }

    fn value(self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.started).as_secs_f32()
            / SELECTION_DURATION.as_secs_f32())
        .min(1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        let target = if self.selected { 1.0 } else { 0.0 };
        if t == 1.0 {
            target
        } else {
            self.from + (target - self.from) * eased
        }
    }

    fn update(&mut self, selected: bool, now: Instant, animate: bool) -> f32 {
        if !animate {
            *self = Self::settled(selected, now);
        } else if selected != self.selected {
            self.from = self.value(now);
            self.selected = selected;
            self.started = now;
        }
        self.value(now)
    }
}

pub(in crate::view) fn selection_progress(
    id: &gpui::GlobalElementId,
    selected: bool,
    window: &mut Window,
    cx: &App,
) -> f32 {
    let now = cx.background_executor().now();
    let animate = crate::ui_runtime::current().uses_pane_animations() && !cx.reduce_motion();
    window.with_element_state(id, |state: Option<SelectionTransition>, window| {
        let mut state = state.unwrap_or_else(|| SelectionTransition::settled(selected, now));
        let progress = state.update(selected, now, animate);
        if progress != if selected { 1.0 } else { 0.0 } {
            window.request_animation_frame();
        }
        (progress, state)
    })
}

#[cfg(test)]
mod tests {
    use super::{Instant, SELECTION_DURATION, SelectionTransition};

    #[test]
    fn selection_transition_finishes_and_reverses_without_jumping() {
        let now = Instant::now();
        let mut state = SelectionTransition::settled(false, now);
        assert_eq!(state.update(true, now, true), 0.0);
        let halfway = now + SELECTION_DURATION / 2;
        let expanded = state.update(true, halfway, true);
        assert!(expanded > 0.5 && expanded < 1.0);
        assert_eq!(state.update(false, halfway, true), expanded);
        assert_eq!(state.update(false, halfway + SELECTION_DURATION, true), 0.0);
        state.update(true, halfway + SELECTION_DURATION, true);
        assert_eq!(
            state.update(true, halfway + SELECTION_DURATION * 2, true),
            1.0
        );
    }

    #[test]
    fn reduced_motion_and_newly_visible_nodes_start_settled() {
        let now = Instant::now();
        let mut state = SelectionTransition::settled(true, now);
        assert_eq!(state.value(now), 1.0);
        assert_eq!(state.update(false, now, false), 0.0);
        assert_eq!(state.update(true, now, false), 1.0);
    }
}
