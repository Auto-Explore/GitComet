use crate::preview::{column, popup, row, section};
use gitcomet_diagrams::DiagramKind;
use gitcomet_ui_gpui::GitCometAssets;
use gitcomet_ui_kit::{components::*, theme::AppTheme, ui_scale::UiScale};
use gitcomet_ui_media::{
    diagram_preview::{DiagramInput, DiagramPlacement, DiagramPreview},
    image_preview::{self, Group, ImageMenu, Input, Preferences, SamplingChoice, Source, Zoom},
    rendered_preview::{self, PreviewContent, RenderedPreviewKind, RenderedPreviewMode},
};
use gpui::prelude::*;
use gpui::{
    AnyElement, AssetSource, Bounds, Context, Div, Entity, ImageFormat, Pixels, Point,
    SharedString, Window, div,
};

const DIAGRAM: &str =
    "flowchart LR\n    A[Changes] --> B[Stage]\n    B --> C[Commit]\n    C --> D[Push]";

pub struct Media {
    images: Entity<Group>,
    menu: Option<(ImageMenu, Point<Pixels>)>,
    diagram: RenderedPreviewMode,
}

impl Media {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Preferences::default().set(cx);
        let assets = GitCometAssets::default();
        let artwork = |path: &str| assets.load(path).unwrap().expect("bundled artwork");
        let mut icon = std::io::Cursor::new(Vec::new());
        image::load_from_memory(&artwork("brand/app-icon.png"))
            .expect("bundled icon")
            .thumbnail(128, 128)
            .write_to(&mut icon, image::ImageFormat::Png)
            .expect("icon thumbnail");
        let image = |format, bytes: &[u8]| Input {
            source: Some(Source::new(format, bytes, 16 * 1024 * 1024).expect("valid artwork")),
            ..Default::default()
        };
        let images = cx.new(Group::new);
        images.update(cx, |group, cx| {
            group.allow_overlay(true, cx);
            group.set_inputs(
                "gallery".into(),
                [
                    image(ImageFormat::Png, icon.get_ref()),
                    image(ImageFormat::Svg, &artwork("brand/logo.svg")),
                    Input::default(),
                ],
                false,
                cx,
            )
        });
        cx.observe(&images, |_, _, cx| cx.notify()).detach();
        Self {
            images,
            menu: None,
            diagram: RenderedPreviewMode::Rendered,
        }
    }

    fn open_menu(
        &mut self,
        menu: ImageMenu,
        _: SharedString,
        pos: Point<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = Some((menu, pos));
        cx.notify();
    }

    fn options(
        &self,
        theme: AppTheme,
        scale: UiScale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (menu, pos) = self.menu?;
        let mut items = div().flex().flex_col();
        match menu {
            ImageMenu::Zoom => {
                for (label, zoom) in [
                    ("Fit", Zoom::Fit),
                    ("50%", Zoom::Scale(0.5)),
                    ("100%", Zoom::Scale(1.)),
                    ("200%", Zoom::Scale(2.)),
                ] {
                    items = items.child(ContextMenuEntry::new(label, label).on_select(
                        theme,
                        scale,
                        cx,
                        move |this, _, window, cx| {
                            image_preview::apply_menu_zoom(zoom, window, cx);
                            this.menu = None;
                            cx.notify();
                        },
                    ));
                }
            }
            ImageMenu::Sampling => {
                let current = Preferences::current(cx);
                for choice in SamplingChoice::modes().chain(SamplingChoice::filters()) {
                    let label = choice.label();
                    items = items.child(
                        ContextMenuEntry::new(label, label)
                            .selected(choice.selected(current))
                            .disabled_reason(choice.disabled_reason(current))
                            .on_select(theme, scale, cx, move |this, _, _, cx| {
                                let prefs = choice.apply(Preferences::current(cx));
                                prefs.set(cx);
                                this.menu = None;
                                cx.notify();
                            })
                            .debug_selector(move || format!("sampling-{label}")),
                    );
                }
            }
        }
        Some(popup(
            Bounds::new(pos, Default::default()),
            window,
            cx,
            |this| this.menu = None,
            items,
        ))
    }

    fn choose(&mut self, choice: SamplingChoice, _: &mut Window, cx: &mut Context<Self>) {
        choice.apply(Preferences::current(cx)).set(cx);
        cx.notify();
    }

    fn comparison(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let toolbar = image_preview::toolbar(
            self.images.clone(),
            theme,
            cx,
            Self::open_menu,
            Self::choose,
        );
        let content = match image_preview::overlay_viewport(self.images.clone(), theme, cx) {
            Some(overlay) => PreviewContent::File(overlay),
            None => PreviewContent::Diff {
                old: image_preview::viewport(self.images.clone(), 0, theme, cx, Self::open_menu),
                new: image_preview::viewport(self.images.clone(), 1, theme, cx, Self::open_menu),
            },
        };
        let comparison = rendered_preview::render("artwork", content, theme, scale.percent());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(toolbar)
            .child(div().h(scale.px(256.)).child(comparison))
    }

    fn diagram(&self, theme: AppTheme, scale: UiScale, cx: &mut Context<Self>) -> Div {
        let control = rendered_preview::mode_toggle(
            RenderedPreviewKind::Diagram,
            self.diagram,
            None,
            theme,
            cx,
            |this, mode, _, cx| {
                this.diagram = mode;
                cx.notify();
            },
        );
        let preview = DiagramPreview {
            id: "gallery-diagram".into(),
            theme,
            source_element: Some(div().w_full().child(DIAGRAM).into_any_element()),
            force_source: self.diagram == RenderedPreviewMode::Source,
            placement: DiagramPlacement::Pane(DiagramInput::Text {
                kind: DiagramKind::Mermaid,
                text: DIAGRAM.into(),
            }),
        };
        let content = PreviewContent::File(preview.into_any_element());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(row().child(control))
            .child(div().h(scale.px(200.)).child(rendered_preview::render(
                "flow",
                content,
                theme,
                scale.percent(),
            )))
    }
}

impl Render for Media {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = AppTheme::current(cx);
        let scale = UiScale::current(cx);
        column()
            .child(section(theme, "Image comparison", "Compare the app icon with its vector logo. Drag the Swipe divider or the Transparency slider to see how the edges move. The grid reveals the transparent corners.", self.comparison(theme, scale, cx)))
            .child(section(theme, "Diagram preview", "Switch between the Mermaid source and its rendered diagram.", self.diagram(theme, scale, cx)))
            .children(self.options(theme, scale, window, cx))
    }
}
