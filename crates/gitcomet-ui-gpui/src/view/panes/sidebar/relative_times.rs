use super::SidebarPaneView;
use std::time::Duration;

/// "5 mins ago" moves on by the minute without any state change.
const RELATIVE_TIME_REPAINT: Duration = Duration::from_secs(60);

/// A repaint each minute while a drawn row shows a relative time, and no
/// timer otherwise.
#[derive(Default)]
pub(super) struct RelativeTimeRepaint {
    /// Set by each frame that draws a time, cleared by each tick.
    shown: bool,
    task: Option<gpui::Task<()>>,
}

impl SidebarPaneView {
    pub(in crate::view) fn keep_relative_times_fresh(&mut self, cx: &mut gpui::Context<Self>) {
        self.relative_time_repaint.shown = true;
        if self.relative_time_repaint.task.is_some() {
            return;
        }
        self.relative_time_repaint.task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(RELATIVE_TIME_REPAINT).await;
                let Ok(shown) = this.update(cx, |this, cx| {
                    let repaint = &mut this.relative_time_repaint;
                    let shown = std::mem::take(&mut repaint.shown);
                    if shown {
                        cx.notify();
                    } else {
                        repaint.task = None;
                    }
                    shown
                }) else {
                    return;
                };
                if !shown {
                    return;
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests;
