use super::{SettingsSection, SettingsWindowView};
use crate::font_preferences;
use crate::preference_writer::PreferenceWriter;
use crate::theme::AppTheme;
use crate::view::components;
use crate::view::preference_change::PreferenceChange;
use gitcomet_ui_kit::interaction::{ControlActivation, ControlInteractionExt as _};
use gitcomet_ui_kit::tooltip::GitCometTooltipExt as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Div, Entity, Stateful, Subscription, UniformListScrollHandle, Window,
    div, px, uniform_list,
};
use std::ops::Range;
use std::sync::{Arc, LazyLock};

const INSTALL_FONTS_URL: &str = "https://github.com/notofonts/noto-cjk/blob/main/Sans/README.md";
static FALLBACK_FONT_WRITER: LazyLock<PreferenceWriter> = LazyLock::new(PreferenceWriter::default);

pub(super) struct FontPickers {
    pub(super) ui_options: Arc<[String]>,
    pub(super) editor_options: Arc<[String]>,
    fallback_options: Arc<[String]>,
    pub(super) fallback_search: Entity<components::TextInput>,
    fallback_scroll: UniformListScrollHandle,
    _fallback_search_subscription: Subscription,
}

impl FontPickers {
    pub(super) fn new(window: &mut Window, cx: &mut gpui::Context<SettingsWindowView>) -> Self {
        let fallback_search = cx.new(|cx| {
            components::TextInput::new(
                components::TextInputOptions {
                    placeholder: "Search fonts to add".into(),
                    ..Default::default()
                },
                window,
                cx,
            )
        });
        let fallback_search_subscription = cx.subscribe(
            &fallback_search,
            |view, _, _: &crate::kit::TextInputChanged, cx| {
                view.font_pickers
                    .fallback_scroll
                    .scroll_to_item(0, gpui::ScrollStrategy::Top);
                cx.notify();
            },
        );
        Self {
            ui_options: font_preferences::ui_font_options(window),
            editor_options: font_preferences::editor_font_options(window),
            fallback_options: font_preferences::fallback_font_options(window),
            fallback_search,
            fallback_scroll: UniformListScrollHandle::default(),
            _fallback_search_subscription: fallback_search_subscription,
        }
    }
}

impl SettingsWindowView {
    pub(super) fn fallback_font_rows(
        &self,
        card: Stateful<Div>,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        let preferences = font_preferences::current(cx);
        let families = preferences.fallback_families();
        let label = if families.is_empty() {
            "Automatic".into()
        } else {
            format!("{} custom", families.len()).into()
        };
        let expanded = self.expanded_section == Some(SettingsSection::FallbackFonts);
        let card = card.child(
            self.summary_row(
                "settings_fallback_fonts",
                "Fallback fonts",
                label,
                expanded,
                theme,
            )
            .on_activate(
                false,
                ControlActivation::Action,
                cx.listener(|this, _, _, cx| {
                    this.toggle_section(SettingsSection::FallbackFonts, cx);
                }),
            ),
        );
        if !expanded {
            return card;
        }

        card.child(
            self.detail_container("settings_fallback_fonts_detail", theme)
                .children(families.iter().enumerate().map(|(index, family)| {
                    self.fallback_font_row(index, family, families.len(), theme, cx)
                }))
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .id("settings_fallback_font_search")
                        .debug_selector(|| "settings_fallback_font_search".to_string())
                        .child(self.font_pickers.fallback_search.clone()),
                )
                .child(self.fallback_font_picker(families, theme, cx))
                .child(
                    self.link_row(
                        "settings_install_fonts",
                        "Install fonts",
                        "Noto CJK".into(),
                        theme,
                    )
                    .on_activate(
                        false,
                        ControlActivation::Action,
                        |_, _, cx| {
                            crate::view::platform_open::open_url_later(INSTALL_FONTS_URL, cx);
                        },
                    ),
                )
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .text_size(theme.ui_text(12.0))
                        .text_color(theme.colors.foreground.secondary)
                        .child(font_installation_hint()),
                ),
        )
    }

    fn fallback_font_row(
        &self,
        index: usize,
        family: &str,
        count: usize,
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> Div {
        let available = self
            .font_pickers
            .fallback_options
            .iter()
            .any(|name| name.eq_ignore_ascii_case(family));
        div()
            .flex()
            .items_center()
            .min_w(px(0.0))
            .gap_1()
            .px_2()
            .py_1()
            .child(
                div()
                    .id(format!("settings_fallback_font_{family}_name"))
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .child(family.to_owned())
                    .gitcomet_tooltip(theme, family.to_owned().into()),
            )
            .when(!available, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_color(theme.colors.foreground.secondary)
                        .child("Unavailable"),
                )
            })
            .child(
                components::Button::new(format!("settings_fallback_font_{family}_up"), "Up")
                    .disabled(index == 0)
                    .on_click(theme, cx, move |this, _, _, cx| {
                        this.move_fallback_font(index, -1, cx)
                    })
                    .aria_label(format!("Move {family} up")),
            )
            .child(
                components::Button::new(format!("settings_fallback_font_{family}_down"), "Down")
                    .disabled(index + 1 == count)
                    .on_click(theme, cx, move |this, _, _, cx| {
                        this.move_fallback_font(index, 1, cx)
                    })
                    .aria_label(format!("Move {family} down")),
            )
            .child(
                components::Button::new(
                    format!("settings_fallback_font_{family}_remove"),
                    "Remove",
                )
                .on_click(theme, cx, move |this, _, _, cx| {
                    this.remove_fallback_font(index, cx)
                })
                .aria_label(format!("Remove {family}")),
            )
    }

    fn fallback_font_picker(
        &self,
        families: &[String],
        theme: AppTheme,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let query = self
            .font_pickers
            .fallback_search
            .read(cx)
            .text()
            .trim()
            .to_lowercase();
        let options = self
            .font_pickers
            .fallback_options
            .iter()
            .filter(|name| {
                !families
                    .iter()
                    .any(|family| family.eq_ignore_ascii_case(name))
            })
            .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
            .cloned()
            .collect::<Vec<_>>();
        let count = options.len();
        let list = if options.is_empty() {
            self.empty_dropdown_list("No matching fonts to add.", theme)
        } else {
            let rows = cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|index| options.get(index).map(|name| (index, name.clone())))
                    .map(|(index, name)| {
                        this.font_option_row_for_family(
                            "settings_fallback_font_option",
                            index,
                            &name,
                            false,
                            theme,
                        )
                        .on_activate(
                            false,
                            ControlActivation::Action,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.add_fallback_font(name.clone(), cx);
                            }),
                        )
                        .into_any_element()
                    })
                    .collect::<Vec<_>>()
            });
            super::restrict_scroll_to_vertical_axis(
                uniform_list("settings_fallback_font_options", count, rows)
                    .size_full()
                    .track_scroll(&self.font_pickers.fallback_scroll)
                    .on_scroll_wheel({
                        let scroll = self.font_pickers.fallback_scroll.clone();
                        move |event, window, cx| {
                            if super::uniform_list_should_stop_scroll_propagation(
                                &scroll, event, window,
                            ) {
                                cx.stop_propagation();
                            }
                        }
                    }),
            )
            .into_any_element()
        };
        self.dropdown_list_container(
            "settings_fallback_font_options_container",
            "settings_fallback_font_options_scrollbar",
            self.font_pickers.fallback_scroll.clone(),
            count,
            super::SETTINGS_DROPDOWN_COMPACT_ROW_HEIGHT_PX,
            0.0,
            list,
            theme,
        )
        .into_any_element()
    }

    fn add_fallback_font(&self, family: String, cx: &mut gpui::Context<Self>) {
        let mut families = font_preferences::current(cx).fallback_families().to_vec();
        if !families
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&family))
        {
            families.push(family);
            self.apply_fallback_fonts(families, cx);
        }
    }

    fn remove_fallback_font(&self, index: usize, cx: &mut gpui::Context<Self>) {
        let mut families = font_preferences::current(cx).fallback_families().to_vec();
        if index < families.len() {
            families.remove(index);
            self.apply_fallback_fonts(families, cx);
        }
    }

    fn move_fallback_font(&self, index: usize, offset: isize, cx: &mut gpui::Context<Self>) {
        let mut families = font_preferences::current(cx).fallback_families().to_vec();
        if let Some(destination) = index.checked_add_signed(offset)
            && index < families.len()
            && destination < families.len()
        {
            families.swap(index, destination);
            self.apply_fallback_fonts(families, cx);
        }
    }

    fn apply_fallback_fonts(&self, families: Vec<String>, cx: &mut gpui::Context<Self>) {
        let preferences = font_preferences::set_fallback_families(cx, &families);
        let families = preferences.fallback_families().to_vec();
        let sequence = FALLBACK_FONT_WRITER.next();
        let write = cx.background_spawn(async move {
            FALLBACK_FONT_WRITER.persist(sequence, || {
                gitcomet_state::session::persist_font_fallback_families(families)
            })
        });
        cx.spawn(async move |view, cx| {
            if let Err(error) = write.await
                && FALLBACK_FONT_WRITER.is_current(sequence)
            {
                let _ = view.update(cx, |this, cx| {
                    this.push_main_window_toast(
                        components::ToastKind::Error,
                        format!("Could not save fallback fonts. {error}"),
                        cx,
                    );
                });
            }
        })
        .detach();
        self.broadcast_preference(PreferenceChange::Fonts, cx);
        cx.notify();
    }
}

fn font_installation_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Install the downloaded fonts in Font Book, then restart the app."
    } else if cfg!(target_os = "windows") {
        "Install fonts in Settings → Personalization → Fonts, then restart the app."
    } else {
        "Install the downloaded fonts or your distribution's Noto CJK package, then restart the app."
    }
}
