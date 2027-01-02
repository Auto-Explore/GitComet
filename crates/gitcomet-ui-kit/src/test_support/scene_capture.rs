//! What a window hands to its renderer.

use gpui::{
    AssetSource, BgraImage, DevicePixels, HeadlessAtlas, MonochromeSprite, PlatformAtlas,
    PlatformHeadlessRenderer, PolychromeSprite, Quad, Scene, Size, TestAppBuilder, TestAppContext,
};
use std::cell::{Ref, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// Stands in for the renderer of a test's windows and keeps the last scene one
/// of them drew, which takes no GPU.
#[derive(Clone, Default)]
pub struct SceneCapture {
    scene: Rc<RefCell<Captured>>,
    atlas: Rc<HeadlessAtlas>,
}

#[derive(Default)]
struct Captured {
    quads: Vec<Quad>,
    monochrome_sprites: Vec<MonochromeSprite>,
    polychrome_sprites: Vec<PolychromeSprite>,
}

impl SceneCapture {
    /// An application whose windows this captures.
    pub fn app(&self) -> TestAppContext {
        self.builder().build()
    }

    /// Like [`Self::app`], with the images and icons of `assets`.
    pub fn app_with_assets(&self, assets: impl AssetSource) -> TestAppContext {
        self.builder().with_assets(Arc::new(assets)).build()
    }

    fn builder(&self) -> TestAppBuilder {
        let capture = self.clone();
        TestAppContext::builder().with_renderer_factory(move || Ok(Some(Box::new(capture.clone()))))
    }

    pub fn quads(&self) -> Ref<'_, [Quad]> {
        Ref::map(self.scene.borrow(), |scene| scene.quads.as_slice())
    }

    /// The glyphs and the icons, each in one colour.
    pub fn monochrome_sprites(&self) -> Ref<'_, [MonochromeSprite]> {
        Ref::map(self.scene.borrow(), |scene| {
            scene.monochrome_sprites.as_slice()
        })
    }

    /// The images.
    pub fn polychrome_sprites(&self) -> Ref<'_, [PolychromeSprite]> {
        Ref::map(self.scene.borrow(), |scene| {
            scene.polychrome_sprites.as_slice()
        })
    }
}

impl PlatformHeadlessRenderer for SceneCapture {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> gpui::Result<BgraImage> {
        self.render_scene(scene, size)?;
        BgraImage::from_bgra(1, 1, vec![0; 4])
    }

    fn render_scene(&mut self, scene: &Scene, _: Size<DevicePixels>) -> gpui::Result<()> {
        *self.scene.borrow_mut() = Captured {
            quads: scene.quads.clone(),
            monochrome_sprites: scene.monochrome_sprites.clone(),
            polychrome_sprites: scene.polychrome_sprites.clone(),
        };
        Ok(())
    }

    fn sprite_atlas(&self) -> Rc<dyn PlatformAtlas> {
        self.atlas.clone()
    }
}
