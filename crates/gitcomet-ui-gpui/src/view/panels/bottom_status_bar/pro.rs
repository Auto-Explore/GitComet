use super::{AppTheme, TooltipCard, brand_mark, svg_icon, with_alpha};
use crate::theme::{mix_colors, readable_chip_foreground};
use crate::ui_scale::UiScale;
use gitcomet_core::identity::{self, ProductIdentity};
use gpui::prelude::*;
use gpui::{Div, FontWeight, SharedString, div, px};

const BENEFITS: [(&str, &str); 3] = [
    ("icons/git_merge.svg", "Review and merge pull requests"),
    ("icons/history.svg", "Resume agent sessions in History"),
    ("icons/folder.svg", "Set a Git identity for each project"),
];

const JAN_11_2027_UTC: u64 = 1_799_625_600;
const OFFER_CODE: &str = "HOLIDAYS_26";
const OFFER_DISCOUNT: &str = "30%";
const OFFER_LABEL: &str = "Limited-time promo code";

pub(super) struct ProTooltip {
    name: SharedString,
    thanks: SharedString,
    offer: bool,
}

impl ProTooltip {
    /// The benefits and the offer are GitComet's own, so a product that only
    /// supplies an editions link keeps a plain tooltip.
    pub(super) fn describes(product: &ProductIdentity) -> bool {
        let default = ProductIdentity::gitcomet();
        product.display_name() == default.display_name()
            && product.app_id() == default.app_id()
            && product.links().editions == default.links().editions
    }

    pub(super) fn current() -> Self {
        Self::at(
            identity::current(),
            gitcomet_state::session::unix_time_now(),
        )
    }

    fn at(product: &ProductIdentity, now: u64) -> Self {
        let name = product.display_name();
        Self {
            name: name.to_owned().into(),
            thanks: format!("Thanks for supporting {name}!").into(),
            offer: (1..JAN_11_2027_UTC).contains(&now),
        }
    }
}

impl TooltipCard for ProTooltip {
    fn plain_text(&self) -> SharedString {
        let mut lines = vec![format!("{} Pro", self.name)];
        lines.extend(BENEFITS.map(|(_, text)| text.to_owned()));
        if self.offer {
            lines.push(format!("{OFFER_DISCOUNT} off\n{OFFER_LABEL}: {OFFER_CODE}"));
        }
        lines.push(self.thanks.to_string());
        lines.join("\n").into()
    }

    fn render(&self, theme: AppTheme, scale: UiScale) -> Div {
        let accent = theme.colors.accent.foreground;
        let inset = scale.px(14.0);
        let heading = div()
            .debug_selector(|| "pro_tooltip_heading".into())
            .flex()
            .items_center()
            .gap(scale.px(9.0))
            .px(inset)
            .py(scale.px(10.0))
            .rounded_t(px((theme.radii.popover - 1.0).max(0.0)))
            .bg(gpui::rgb(0x0d0f13))
            .child(brand_mark(scale.ui_text(24.0), "pro_tooltip_mark"))
            .child(
                div()
                    .text_size(theme.ui_text(15.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui::rgb(0xeff1f5))
                    .child(self.name.clone()),
            )
            .child(pro_badge(scale))
            .child(
                gpui::svg()
                    .path("icons/constellation.svg")
                    .ml_auto()
                    .w(scale.px(58.0))
                    .h(scale.px(28.0))
                    .text_color(gpui::rgb(0xefc55a)),
            );
        let benefits = div()
            .flex()
            .flex_col()
            .gap(scale.px(8.0))
            .children(BENEFITS.map(|(icon, text)| {
                div()
                    .flex()
                    .items_center()
                    .gap(scale.px(9.0))
                    .child(svg_icon(icon, accent, scale.ui_text(14.0)))
                    .child(div().min_w_0().child(text))
            }));
        let thanks = div()
            .debug_selector(|| "pro_tooltip_thanks".into())
            .flex()
            .items_center()
            .justify_center()
            .gap(scale.px(6.0))
            .text_size(theme.ui_text(11.0))
            .text_color(theme.colors.foreground.secondary)
            .child(svg_icon(
                "icons/heart.svg",
                theme.colors.status.danger.foreground,
                scale.ui_text(13.0),
            ))
            .child(self.thanks.clone());
        div()
            .flex()
            .flex_col()
            .line_height(scale.ui_text(17.0))
            .child(heading)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(scale.px(12.0))
                    .px(inset)
                    .py(scale.px(12.0))
                    .child(benefits)
                    .when(self.offer, |body| body.child(offer(theme, scale)))
                    .child(thanks),
            )
    }
}

fn pro_badge(scale: UiScale) -> Div {
    div()
        .debug_selector(|| "pro_tooltip_badge".into())
        .flex_none()
        .rounded(scale.px(3.0))
        .px(scale.px(5.0))
        .line_height(scale.ui_text(15.0))
        .font_family("monospace")
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(scale.ui_text(10.0))
        .text_color(gpui::rgb(0x2b1800))
        .bg(gpui::linear_gradient(
            180.0,
            gpui::linear_color_stop(gpui::rgb(0xffeaa4), 0.0),
            gpui::linear_color_stop(gpui::rgb(0xd89a2a), 1.0),
        ))
        .child("PRO")
}

fn offer(theme: AppTheme, scale: UiScale) -> Div {
    let accent = theme.colors.accent.foreground;
    let fill = mix_colors(theme.colors.surface.raised, accent, 0.1);
    let ink = mix_colors(accent, theme.colors.foreground.emphasis, 0.2);
    let discount = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(scale.px(12.0))
        .rounded_l(px((theme.radii.control - 1.0).max(0.0)))
        .bg(fill)
        .text_color(readable_chip_foreground(theme, fill, ink))
        .font_weight(FontWeight::BOLD)
        .child(
            div()
                .text_size(theme.ui_text(20.0))
                .line_height(scale.ui_text(24.0))
                .child(OFFER_DISCOUNT),
        )
        .child("OFF");
    let details = div()
        .flex()
        .flex_col()
        .px(scale.px(12.0))
        .py(scale.px(8.0))
        .text_size(theme.ui_text(11.0))
        .text_color(theme.colors.foreground.secondary)
        .child(OFFER_LABEL)
        .child(
            div()
                .debug_selector(|| "pro_tooltip_code".into())
                .font_family("monospace")
                .text_size(theme.ui_text(14.0))
                .line_height(scale.ui_text(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.colors.foreground.emphasis)
                .child(OFFER_CODE),
        );
    div()
        .debug_selector(|| "pro_tooltip_offer".into())
        .flex()
        .rounded(px(theme.radii.control))
        .overflow_hidden()
        .border_1()
        .border_color(with_alpha(accent, 0.3))
        .child(discount)
        .child(details)
}

#[cfg(test)]
mod tests {
    use super::{AppTheme, ProTooltip, ProductIdentity, TooltipCard};
    use gitcomet_core::identity::ProductLinks;
    use gitcomet_ui_kit::test_support::TestWindows as _;
    use gitcomet_ui_kit::test_support::{hover_tooltip, use_real_text_backend};
    use gitcomet_ui_kit::tooltip::GitCometTooltipExt;
    use gpui::prelude::*;
    use gpui::{TestAppContext, Window, div, px, size};

    const LAST_OFFER_SECOND: u64 = 1_799_625_599;

    struct LastOfferSecond;

    impl Render for LastOfferSecond {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut theme = AppTheme::gitcomet_dark();
            theme.metrics.ui_font_size_px = 24;
            div()
                .id("offer")
                .debug_selector(|| "offer".into())
                .size_8()
                .gitcomet_tooltip_card(theme, || {
                    ProTooltip::at(&ProductIdentity::gitcomet(), LAST_OFFER_SECOND)
                })
        }
    }

    #[gpui::test]
    fn holiday_offer_ends_at_midnight_utc_after_january_10(cx: &mut TestAppContext) {
        use_real_text_backend(cx);
        let (_, cx) = cx.open_view(|_, _| LastOfferSecond);
        cx.simulate_resize(size(px(820.0), px(560.0)));
        let last_second = hover_tooltip(cx, "offer").unwrap();
        assert!(last_second.contains("30% off\nLimited-time promo code: HOLIDAYS_26"));
        assert!(!last_second.contains("Jan 10, 2027"));
        let active = cx.debug_bounds("tooltip_bubble").unwrap();
        let offer = cx.debug_bounds("pro_tooltip_offer").unwrap();
        let code = cx.debug_bounds("pro_tooltip_code").unwrap();
        assert!(active.left() >= px(0.0) && active.bottom() <= px(560.0));
        assert!(offer.contains(&code.center()));

        let expired = ProTooltip::at(&ProductIdentity::gitcomet(), LAST_OFFER_SECOND + 1);
        assert!(!expired.offer);
        let expired = expired.plain_text();
        assert!(!expired.contains("HOLIDAYS_26"));
        assert!(!expired.contains("30%"));
        assert!(expired.contains("Review and merge pull requests"));
        assert!(expired.ends_with("Thanks for supporting GitComet!"));
    }

    #[test]
    fn another_product_does_not_inherit_the_benefits_or_the_promotion() {
        static LINKS: ProductLinks =
            ProductLinks::new().with_editions("https://example.com/editions");
        assert!(ProTooltip::describes(&ProductIdentity::gitcomet()));
        for product in [
            ProductIdentity::gitcomet().with_app_id("org.example.client"),
            ProductIdentity::gitcomet().with_display_name("Example"),
            ProductIdentity::gitcomet().with_links(&LINKS),
        ] {
            assert!(!ProTooltip::describes(&product));
        }
    }
}
