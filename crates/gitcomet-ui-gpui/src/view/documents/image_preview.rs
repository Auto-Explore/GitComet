use super::*;
use crate::view::image_preview::{self, Group, Input, OpenMenu, Source, raster_format};

pub(super) fn decode_image(path: &Path, bytes: &[u8]) -> Result<Input, String> {
    decode_image_with_limit(path, bytes, 512 * 1024 * 1024)
}

fn decode_image_with_limit(path: &Path, bytes: &[u8], detail_limit: u64) -> Result<Input, String> {
    let guessed = image::guess_format(bytes).ok();
    let format = match guessed {
        Some(_) => crate::view::diff_utils::image_format_for_bytes(bytes),
        None => Some(gpui::ImageFormat::Svg),
    };
    let Some((format, source)) = format
        .and_then(|format| Source::new(format, bytes, detail_limit).map(|source| (format, source)))
    else {
        return match guessed {
            Some(encoding) => {
                let preview = if let Some(format) = format {
                    panes::diff::diff_cache::render_raster_image_diff_preview(format, bytes)
                        .ok_or("Image exceeds the preview limit or is invalid")?
                } else {
                    decode_standalone_raster_fallback(encoding, bytes)?
                };
                Ok(Input {
                    preview: Some(preview),
                    ..Default::default()
                })
            }
            None => match image_preview::svg::parse(bytes) {
                Ok(_) => Err("SVG image exceeds the preview limit".into()),
                Err(error) => {
                    let native =
                        image_format_for_path(path)
                            .and_then(raster_format)
                            .map(|format| {
                                image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
                                    .into_decoder()
                            });
                    Err(match native {
                        Some(Err(raster)) => raster.to_string(),
                        _ => error.to_string(),
                    })
                }
            },
        };
    };
    let preview = match source.svg() {
        Some(tree) => panes::diff::diff_cache::render_svg_image_diff_preview(tree),
        None => panes::diff::diff_cache::render_raster_image_diff_preview(format, bytes),
    };
    Ok(Input {
        source: Some(source),
        preview,
        frame: 0,
    })
}

fn decode_standalone_raster_fallback(
    encoding: image::ImageFormat,
    bytes: &[u8],
) -> Result<Arc<gpui::RenderImage>, String> {
    use image::ImageDecoder as _;
    let mut decoder = image::ImageReader::with_format(std::io::Cursor::new(bytes), encoding)
        .into_decoder()
        .map_err(|error| error.to_string())?;
    crate::view::image_preview::limit_decoder(&mut decoder, 512 * 1024 * 1024)
        .map_err(|error| error.to_string())?;
    let orientation = decoder.orientation().map_err(|error| error.to_string())?;
    let mut image =
        image::DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    let mut pixels = image.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
        pixels,
    )])))
}

impl StandaloneBuffer {
    pub(super) fn image_ready(&self) -> bool {
        self.image && !self.loading() && self.error().is_none()
    }

    pub(super) fn render_image(
        &mut self,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        if self.image_input.source.is_none() {
            if let Some(group) = self.image_group.as_ref() {
                group.update(cx, |group, cx| {
                    group.set_inputs(
                        self.identity().0.to_string_lossy().into_owned(),
                        Default::default(),
                        false,
                        cx,
                    )
                });
            }
            let theme = self.theme;
            let Some(preview) = self.image_input.preview.clone() else {
                return (
                    components::empty_state_message(theme, "Preview unavailable.")
                        .into_any_element(),
                    None,
                );
            };
            return (
                gpui::img(preview)
                    .id("document_image_fallback")
                    .debug_selector(|| "document_image_fallback".into())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain)
                    .with_fallback(move || {
                        components::empty_state_message(theme, "Preview unavailable.")
                            .into_any_element()
                    })
                    .into_any_element(),
                None,
            );
        }
        let group = if let Some(group) = self.image_group.as_ref() {
            group.clone()
        } else {
            // Documents share the main pane's tiles; one of them shows at a time.
            let owner = self.root.upgrade().map(|root| {
                root.read(cx)
                    .diff_renderer
                    .read(cx)
                    .image_preview_group
                    .clone()
            });
            let group = cx.new(|cx| match owner {
                Some(owner) => Group::shared(&owner, cx),
                None => Group::new(cx),
            });
            cx.observe(&group, |_, _, cx| cx.notify()).detach();
            self.image_group = Some(group.clone());
            group
        };
        let paused = group.read(cx).paused;
        let deadline = if paused {
            self.image_animation.frame_started_at = None;
            None
        } else {
            DiffRenderer::advance_file_image_preview_side(
                &mut self.image_animation,
                self.image_input.preview.as_ref(),
                std::time::Instant::now(),
                image_preview::animates(window, cx),
            )
        };
        self.image_timer
            .schedule(deadline, |this: &mut Self| &mut this.image_timer, cx);
        self.image_input.frame = self.image_animation.frame_index;
        let target = self.identity().0.to_string_lossy().into_owned();
        let cap = preview_path_uses_scale_down(&self.identity().0);
        group.update(cx, |group, cx| {
            group.set_inputs(
                target,
                [self.image_input.clone(), Input::default(), Input::default()],
                cap,
                cx,
            )
        });
        let open_menu: OpenMenu<Self> = |this, menu, invoker, position, window, cx| {
            let request = PopoverRequest::image_menu(menu, invoker);
            let _ = this.root.update(cx, |root, cx| {
                root.open_popover_at(request, position, window, cx)
            });
        };
        let choose: image_preview::Choose<Self> = |this, choice, _, cx| {
            let _ = this.root.update(cx, |root, cx| {
                root.diff_renderer
                    .update(cx, |pane, cx| pane.set_image_preferences(choice, cx))
            });
        };
        let controls = image_preview::toolbar(group.clone(), self.theme, cx, open_menu, choose);
        (
            image_preview::viewport(group, 0, self.theme, cx, open_menu),
            Some(controls),
        )
    }
}

#[cfg(test)]
mod tests;
