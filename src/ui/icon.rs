//! The icons of other apps in the window. They are read in the background, and until then their
//! place stays empty. An app without one gets its first letter.

use super::text::{Type, words};
use super::theme::*;
use super::{Life, View};
use crate::icons;
use gpui::{AnyElement, Context, Hsla, RenderImage, Window, div, img, prelude::*, px};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Whose icon it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum IconOf {
    File(PathBuf),
    /// An app with a profile, by its file name.
    App(String),
}

enum Icon {
    Loading,
    Missing,
    /// The picture, and how it was last drawn: at which size, and that drawing.
    Known(image::RgbaImage, Option<(u32, Arc<RenderImage>)>),
}

#[derive(Default)]
pub(super) struct Icons(HashMap<IconOf, Icon>);

impl View {
    /// An icon of `size`, or a letter in `back` on a disc of `front`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn icon(
        &mut self,
        of: &IconOf,
        name: &str,
        size: f32,
        front: Hsla,
        back: Hsla,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = div().flex_none().size(px(size));
        match self.icons.0.get_mut(of) {
            Some(Icon::Known(icon, drawn)) => {
                let dots = (size * window.scale_factor()).round() as u32;
                if drawn.as_ref().is_none_or(|d| d.0 != dots) {
                    let image = RenderImage::new(vec![image::Frame::new(icons::resized(icon, dots))]);
                    *drawn = Some((dots, Arc::new(image)));
                }
                let drawn = drawn.as_ref().expect("just drawn").1.clone();
                place.child(img(drawn).size(px(size))).into_any_element()
            }
            Some(Icon::Loading) => place.into_any_element(),
            Some(Icon::Missing) => {
                let letter = name.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                let kind = Type::new(size * 0.58, HEAVY);
                let disc = place.rounded(px(size / 2.0)).bg(front).flex().items_center().justify_center();
                disc.child(words(letter, kind, back)).into_any_element()
            }
            None => {
                self.read_icon(of.clone(), cx);
                place.into_any_element()
            }
        }
    }

    fn read_icon(&mut self, of: IconOf, cx: &mut Context<Self>) {
        self.icons.0.insert(of.clone(), Icon::Loading);
        let (store, search) = (self.state.store.clone(), self.life != Life::Test);
        let wanted = of.clone();
        let reading = cx.background_executor().spawn(async move {
            match &wanted {
                IconOf::File(path) => icons::of_file(path),
                IconOf::App(exe) => icons::of_app(exe, search, &store),
            }
        });
        self.take_icon(of, reading, cx);
    }

    /// An app was given a profile, so its icon has to be there from now on.
    pub(super) fn keep_icon(&mut self, exe: &str, path: PathBuf, cx: &mut Context<Self>) {
        let of = IconOf::App(exe.into());
        self.icons.0.insert(of.clone(), Icon::Loading);
        let (store, exe) = (self.state.store.clone(), exe.to_owned());
        let reading = cx.background_executor().spawn(async move {
            let icon = icons::of_file(&path)?;
            icons::keep(&icon, &exe, &store);
            Some(icon)
        });
        self.take_icon(of, reading, cx);
    }

    fn take_icon(&mut self, of: IconOf, reading: gpui::Task<Option<image::RgbaImage>>, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            let icon = reading.await.map_or(Icon::Missing, |i| Icon::Known(i, None));
            let _ = view.update(cx, |v, cx| {
                v.icons.0.insert(of, icon);
                cx.notify();
            });
        })
        .detach();
    }
}
