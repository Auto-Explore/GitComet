use gpui::{Animation, AnimationExt, ElementId, IntoElement, Pixels, Styled, Transformation};

pub const STASH_ICON_PATH: &str = "icons/stash.svg";
pub const SUBMODULE_ICON_PATH: &str = "icons/submodule.svg";
pub const GIT_MERGE_ICON_PATH: &str = "icons/git_merge.svg";
/// Graph-node variant of [`STASH_ICON_PATH`]: same artwork with a heavier stroke
/// so it stays legible inside a 16px node. The retained-mode icon keeps
/// its own weight for the sidebar and action bar.
pub const GIT_STASH_NODE_ICON_PATH: &str = "icons/git_stash.svg";

/// A branch with no upstream: a cloud struck through at 45°, bottom-left to
/// top-right. Mirrors the deleted upstream's cloud-off slash to stay distinct.
pub const NO_UPSTREAM_ICON_PATH: &str = "icons/cloud_unlinked.svg";

pub fn svg_icon(
    path: impl Into<gpui::SharedString>,
    color: impl Into<gpui::Hsla>,
    size: impl Into<gpui::AbsoluteLength>,
) -> gpui::Svg {
    gpui::svg()
        .path(path)
        .size(size.into())
        .text_color(color)
        .flex_shrink_0()
}

/// Spinner frame rate. Every animation frame redraws the whole window, so an
/// uncapped spinner costs a full frame per display refresh (60-120 Hz) for as
/// long as it is visible; at 30 Hz the 850 ms turn still reads as smooth.
const SPINNER_MAX_FPS: f32 = 30.0;

pub fn svg_spinner(id: impl Into<ElementId>, color: gpui::Rgba, size: Pixels) -> impl IntoElement {
    let spinner = svg_icon("icons/spinner.svg", color, size);
    if !crate::ui_runtime::current().uses_spinner_animation() {
        return spinner.into_any_element();
    }
    spinner
        .with_animation(
            id,
            Animation::new(std::time::Duration::from_millis(850))
                .repeat()
                .with_max_fps(SPINNER_MAX_FPS),
            |svg, delta| {
                svg.with_transformation(Transformation::rotate(gpui::radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

/// One fade of a pulsing icon, out and back in.
const PULSE: std::time::Duration = std::time::Duration::from_millis(1600);
/// How faint a pulsing icon gets, as a share of its colour's own alpha.
const PULSE_FAINTEST: f32 = 0.35;

/// An icon fading in and out, for work that goes on with no measure of how
/// far it is. Still where the runtime animates no spinner.
pub fn svg_pulse(
    id: impl Into<ElementId>,
    path: impl Into<gpui::SharedString>,
    color: gpui::Rgba,
    size: Pixels,
) -> impl IntoElement {
    let icon = svg_icon(path, color, size);
    if !crate::ui_runtime::current().uses_spinner_animation() {
        return icon.into_any_element();
    }
    icon.with_animation(
        id,
        Animation::new(PULSE)
            .repeat()
            .with_easing(gpui::pulsating_between(PULSE_FAINTEST, 1.0))
            .with_max_fps(SPINNER_MAX_FPS),
        move |icon, shown| icon.text_color(crate::theme::with_alpha(color, color.a * shown)),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{svg_pulse, svg_spinner};
    use crate::test_support::TestWindows as _;
    use crate::test_support::source_guards::{icon_size_args, unscaled_icon_sizes};
    use crate::ui_runtime::{UiRuntime, with_override};
    use gpui::{AnyElement, Context, IntoElement, Render, Window, px, rgba};
    use std::time::Duration;

    /// One animated icon, and how often it was drawn.
    struct AnimatedIcon {
        icon: fn() -> AnyElement,
        renders: usize,
    }

    impl Render for AnimatedIcon {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            (self.icon)()
        }
    }

    fn spinner() -> AnyElement {
        svg_spinner("spinner", rgba(0xffffffff), px(16.0)).into_any_element()
    }

    fn pulse() -> AnyElement {
        svg_pulse("pulse", "icons/refresh.svg", rgba(0xffffffff), px(16.0)).into_any_element()
    }

    fn renders_during_one_second(icon: fn() -> AnyElement, cx: &mut gpui::TestAppContext) -> usize {
        let (view, cx) = cx.open_view(|_window, _cx| AnimatedIcon { icon, renders: 0 });
        crate::test_support::redraw(cx);
        let before = cx.update(|_window, app| view.read(app).renders);
        for _ in 0..60 {
            cx.advance_clock(Duration::from_secs(1) / 60);
            cx.update(|window, app| window.run_next_frame_callbacks(app));
        }
        cx.update(|_window, app| view.read(app).renders) - before
    }

    #[gpui::test]
    fn deterministic_spinner_does_not_redraw_as_the_clock_advances(cx: &mut gpui::TestAppContext) {
        assert_eq!(renders_during_one_second(spinner, cx), 0);
    }

    #[gpui::test]
    fn live_spinner_redraws_as_the_clock_advances(cx: &mut gpui::TestAppContext) {
        let renders = with_override(UiRuntime::live(), || renders_during_one_second(spinner, cx));
        assert!(
            renders >= 10,
            "a live spinner animates; got {renders} renders"
        );
    }

    #[gpui::test]
    fn deterministic_pulse_does_not_redraw_as_the_clock_advances(cx: &mut gpui::TestAppContext) {
        assert_eq!(renders_during_one_second(pulse, cx), 0);
    }

    #[gpui::test]
    fn live_pulse_redraws_as_the_clock_advances(cx: &mut gpui::TestAppContext) {
        let renders = with_override(UiRuntime::live(), || renders_during_one_second(pulse, cx));
        assert!(
            renders >= 10,
            "a live pulse animates; got {renders} renders"
        );
    }

    #[test]
    fn icon_size_args_finds_the_last_argument() {
        let source = "svg_icon(p, c, px(12.0))\nsvg_spinner(id, c,\n    scaled_px(f(1, 2)),\n)";
        let sizes: Vec<_> = icon_size_args(source)
            .into_iter()
            .map(|(_, arg)| arg)
            .collect();
        assert_eq!(sizes, ["px(12.0)", "scaled_px(f(1, 2))"]);
    }

    /// A raw `px()` icon keeps its 100% size while the UI around it zooms.
    #[test]
    fn icon_sizes_follow_the_ui_scale() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let unscaled = unscaled_icon_sizes(&src_dir, &[]);
        assert!(
            unscaled.is_empty(),
            "icon sizes must go through the UI scale (`scaled_px`, `ui_scale.px`): {unscaled:#?}"
        );
    }
}
