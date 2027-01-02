use std::collections::HashMap;

use eframe::egui;

pub(super) struct Icons {
    textures: HashMap<&'static str, egui::TextureHandle>,
}

impl Icons {
    pub(super) fn load(ctx: &egui::Context) -> Self {
        let mut textures = HashMap::new();
        for &(name, svg) in ICONS {
            let texture =
                load_svg_texture(ctx, &format!("rawsuite_icon_{name}"), svg);
            textures.insert(name, texture);
        }
        Self { textures }
    }

    fn get(&self, name: &str) -> &egui::TextureHandle {
        self.textures.get(name).unwrap_or_else(|| {
            tracing::error!("icon texture not loaded: {name}");
            self.textures
                .get("warning")
                .or_else(|| self.textures.values().next())
                .expect("at least one icon texture must be loaded")
        })
    }

    pub(super) fn image(
        &self,
        name: &str,
        size: f32,
        tint: egui::Color32,
    ) -> egui::Image<'static> {
        let texture = self.get(name);
        egui::Image::new((texture.id(), egui::vec2(size, size))).tint(tint)
    }

    pub(super) fn paint(
        &self,
        painter: &egui::Painter,
        name: &str,
        rect: egui::Rect,
        tint: egui::Color32,
    ) {
        let texture = self.get(name);
        painter.image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
    }
}

const ICONS: &[(&str, &str)] = &[
    ("folder", include_str!("../../../resources/icons/folder.svg")),
    (
        "folder_open",
        include_str!("../../../resources/icons/folder_open.svg"),
    ),
    (
        "folder_plus",
        include_str!("../../../resources/icons/folder_plus.svg"),
    ),
    ("paste", include_str!("../../../resources/icons/paste.svg")),
    ("trash", include_str!("../../../resources/icons/trash.svg")),
    ("check", include_str!("../../../resources/icons/check.svg")),
    ("x", include_str!("../../../resources/icons/x.svg")),
    ("circle", include_str!("../../../resources/icons/circle.svg")),
    ("star", include_str!("../../../resources/icons/star.svg")),
    (
        "arrow_right",
        include_str!("../../../resources/icons/arrow_right.svg"),
    ),
    (
        "arrow_left",
        include_str!("../../../resources/icons/arrow_left.svg"),
    ),
    ("arrow_up", include_str!("../../../resources/icons/arrow_up.svg")),
    ("arrow_down", include_str!("../../../resources/icons/arrow_down.svg")),
    (
        "chevron_right",
        include_str!("../../../resources/icons/chevron_right.svg"),
    ),
    (
        "chevron_left",
        include_str!("../../../resources/icons/chevron_left.svg"),
    ),
    ("chevron_up", include_str!("../../../resources/icons/chevron_up.svg")),
    (
        "chevron_down",
        include_str!("../../../resources/icons/chevron_down.svg"),
    ),
    ("swap", include_str!("../../../resources/icons/swap.svg")),
    ("grid", include_str!("../../../resources/icons/grid.svg")),
    ("loupe", include_str!("../../../resources/icons/loupe.svg")),
    ("compare", include_str!("../../../resources/icons/compare.svg")),
    (
        "compare_slider",
        include_str!("../../../resources/icons/compare_slider.svg"),
    ),
    (
        "multi_compare",
        include_str!("../../../resources/icons/multi_compare.svg"),
    ),
    ("settings", include_str!("../../../resources/icons/settings.svg")),
    ("info", include_str!("../../../resources/icons/info.svg")),
    ("help", include_str!("../../../resources/icons/help.svg")),
    ("palette", include_str!("../../../resources/icons/palette.svg")),
    ("camera", include_str!("../../../resources/icons/camera.svg")),
    ("brush", include_str!("../../../resources/icons/brush.svg")),
    ("layers", include_str!("../../../resources/icons/layers.svg")),
    ("export", include_str!("../../../resources/icons/export.svg")),
    ("tag", include_str!("../../../resources/icons/tag.svg")),
    ("users", include_str!("../../../resources/icons/users.svg")),
    ("calendar", include_str!("../../../resources/icons/calendar.svg")),
    ("duplicate", include_str!("../../../resources/icons/duplicate.svg")),
    ("scissors", include_str!("../../../resources/icons/scissors.svg")),
    ("maximize", include_str!("../../../resources/icons/maximize.svg")),
    ("sliders", include_str!("../../../resources/icons/sliders.svg")),
    ("eye", include_str!("../../../resources/icons/eye.svg")),
    ("pencil", include_str!("../../../resources/icons/pencil.svg")),
    (
        "filmstrip",
        include_str!("../../../resources/icons/filmstrip.svg"),
    ),
    (
        "focus_peak",
        include_str!("../../../resources/icons/focus_peak.svg"),
    ),
    ("warning", include_str!("../../../resources/icons/warning.svg")),
    ("play", include_str!("../../../resources/icons/play.svg")),
    ("list", include_str!("../../../resources/icons/list.svg")),
    ("copy", include_str!("../../../resources/icons/copy.svg")),
    ("plus", include_str!("../../../resources/icons/plus.svg")),
    (
        "refresh_cw",
        include_str!("../../../resources/icons/refresh_cw.svg"),
    ),
    ("target", include_str!("../../../resources/icons/target.svg")),
    ("crop", include_str!("../../../resources/icons/crop.svg")),
    (
        "external_link",
        include_str!("../../../resources/icons/external_link.svg"),
    ),
    (
        "crosshair",
        include_str!("../../../resources/icons/crosshair.svg"),
    ),
    ("share", include_str!("../../../resources/icons/share.svg")),
];

fn load_svg_texture(
    ctx: &egui::Context,
    name: &str,
    svg: &str,
) -> egui::TextureHandle {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default())
        .unwrap_or_else(|error| panic!("failed to parse icon SVG {name}: {error}"));
    let size = tree.size();
    let pixel = 64.0;
    let scale = pixel / size.width().max(size.height()).max(1.0);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).expect("failed to allocate icon pixmap");
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale);
    let mut pixmap_mut = pixmap.as_mut();
    resvg::render(&tree, transform, &mut pixmap_mut);

    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    for (dst, src) in rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(pixmap.data().as_chunks::<4>().0.iter())
    {
        let alpha = src[3];
        if alpha == 0 {
            dst.copy_from_slice(&[0, 0, 0, 0]);
        } else {
            let alpha_u32 = alpha as u32;
            dst[0] = (src[0] as u32 * 255 / alpha_u32) as u8;
            dst[1] = (src[1] as u32 * 255 / alpha_u32) as u8;
            dst[2] = (src[2] as u32 * 255 / alpha_u32) as u8;
            dst[3] = alpha;
        }
    }

    let color =
        egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba);
    ctx.load_texture(name, color, egui::TextureOptions::LINEAR)
}

#[cfg(test)]
mod tests {
    use super::ICONS;
    use std::collections::HashSet;

    #[test]
    fn all_bundled_svg_icons_parse_and_have_unique_names() {
        let mut seen = HashSet::new();
        for &(name, svg) in ICONS {
            assert!(seen.insert(name), "duplicate icon name: {name}");
            let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default())
                .unwrap_or_else(|err| panic!("invalid SVG for icon {name}: {err}"));
            let size = tree.size();
            assert!(
                size.width() > 0.0 && size.height() > 0.0,
                "icon {name} has zero dimension: {size:?}"
            );
        }
    }
}