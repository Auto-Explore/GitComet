use super::*;
use gpui::{Bounds, Context, Pixels, TestAppContext, VisualTestContext};

const LONG_TEXT: &str = "Pull is unavailable while a rebase is in progress: finish or abort the rebase first, then pull the latest changes from the upstream branch.";

struct Tooltips;

impl Render for Tooltips {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::gitcomet_light();
        let target = |id: &'static str| div().id(id).debug_selector(move || id.into()).size_8();
        let stash = |title: &'static str, id: &'static str, branch: &'static str| {
            RichTooltip::default()
                .line()
                .text(title, TooltipTone::Title)
                .text(id, TooltipTone::Muted)
                .line()
                .text(branch, TooltipTone::Normal)
        };
        div()
            .flex()
            .gap_4()
            .child(target("word").gitcomet_tooltip(theme, "Fetch".into()))
            .child(
                target("sentence")
                    .gitcomet_tooltip(theme, "Discard all changes in the working tree".into()),
            )
            .child(target("long").gitcomet_tooltip(theme, LONG_TEXT.into()))
            .child(
                target("rich_words")
                    .gitcomet_rich_tooltip(theme, move |_| stash("user", "x", "main")),
            )
            .child(target("rich_stash").gitcomet_rich_tooltip(theme, move |_| {
                stash("user package-lock", "stash@{1}", "On main")
            }))
    }
}

fn bubble(cx: &mut VisualTestContext, target: &'static str) -> Bounds<Pixels> {
    crate::test_support::hover_tooltip(cx, target).expect("tooltip shows");
    cx.debug_bounds("tooltip_bubble").expect("bubble drawn")
}

#[gpui::test]
fn tooltips_grow_to_their_text_and_wrap_only_at_the_max_width(cx: &mut TestAppContext) {
    crate::test_support::use_real_text_backend(cx);
    let (_, cx) = cx.add_window_view(|_, _| Tooltips);
    cx.simulate_resize(gpui::size(px(1200.0), px(600.0)));

    let word = bubble(cx, "word");
    let sentence = bubble(cx, "sentence");
    assert_eq!(sentence.size.height, word.size.height, "{sentence:?}");

    let rich_words = bubble(cx, "rich_words");
    let rich_stash = bubble(cx, "rich_stash");
    assert_eq!(
        rich_stash.size.height, rich_words.size.height,
        "{rich_stash:?}"
    );

    let long = bubble(cx, "long");
    assert!(long.size.width <= px(TOOLTIP_MAX_WIDTH_PX), "{long:?}");
    assert!(long.size.width > px(TOOLTIP_MAX_WIDTH_PX * 0.8), "{long:?}");
    assert!(long.size.height > word.size.height, "{long:?}");
}
