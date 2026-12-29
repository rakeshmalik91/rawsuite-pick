use super::icons::Icons;
use super::*;

pub(super) fn apply_darkroom_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(16, 21, 32);
    visuals.panel_fill = Color32::from_rgb(14, 18, 28);
    visuals.faint_bg_color = Color32::from_rgb(20, 27, 40);
    visuals.extreme_bg_color = Color32::from_rgb(9, 12, 18);
    visuals.selection.bg_fill = Color32::from_rgb(14, 116, 144);
    ctx.set_visuals(visuals);
}

pub(super) fn load_rgba_texture(
    ctx: &egui::Context,
    name: &str,
    bytes: &[u8],
) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

pub(super) fn paint_fit_texture(painter: &egui::Painter, rect: Rect, tex: &egui::TextureHandle) {
    let sz = tex.size_vec2();
    if sz.x <= 0.0 || sz.y <= 0.0 {
        return;
    }
    let scale = (rect.width() / sz.x).min(rect.height() / sz.y);
    let draw_sz = sz * scale;
    let draw_rect = Rect::from_center_size(rect.center(), draw_sz);
    painter.image(
        tex.id(),
        draw_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

pub(super) fn paint_video_thumb_badge(
    painter: &egui::Painter,
    rect: Rect,
    icons: &Icons,
) {
    let center = rect.center();
    painter.circle_filled(
        center,
        13.0,
        Color32::from_rgba_unmultiplied(8, 12, 20, 210),
    );
    icons.paint(
        painter,
        "play",
        Rect::from_center_size(center, Vec2::splat(12.0)),
        Color32::from_rgb(191, 219, 254),
    );
}

pub(super) fn draw_pill(
    painter: &egui::Painter,
    anchor_pos: Pos2,
    align: egui::Align2,
    text: &str,
    bg: Color32,
    fg: Color32,
) {
    let galley = painter.layout_no_wrap(text.to_string(), FontId::proportional(12.0), fg);
    let pad = Vec2::new(10.0, 5.0);
    let size = galley.size() + pad * 2.0;
    let rect = align.anchor_size(anchor_pos, size);
    painter.rect_filled(rect, CornerRadius::same(7), bg);
    painter.galley(rect.min + pad, galley, fg);
}

pub(super) fn draw_histogram(ui: &mut egui::Ui, stats: &ImageStats) {
    let height = 74.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(9, 12, 18));

    let max_val = (stats.max_bin as f32).ln_1p().max(1.0);
    let dx = rect.width() / 256.0;

    let draw_channel = |bins: &[u32; 256], color: Color32| {
        let mut pts = Vec::with_capacity(256);
        for (i, &cnt) in bins.iter().enumerate() {
            let norm = (cnt as f32).ln_1p() / max_val;
            let x = rect.min.x + i as f32 * dx;
            let y = rect.max.y - 4.0 - norm * (rect.height() - 8.0);
            pts.push(Pos2::new(x, y));
        }
        ui.painter()
            .add(egui::Shape::line(pts, Stroke::new(1.15, color)));
    };

    draw_channel(
        &stats.r,
        Color32::from_rgba_unmultiplied(248, 113, 113, 175),
    );
    draw_channel(&stats.g, Color32::from_rgba_unmultiplied(74, 222, 128, 175));
    draw_channel(&stats.b, Color32::from_rgba_unmultiplied(96, 165, 250, 175));
    draw_channel(
        &stats.luma,
        Color32::from_rgba_unmultiplied(226, 232, 240, 200),
    );
}

pub(super) fn kv_row(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(k)
                .size(11.5)
                .color(Color32::from_rgb(148, 163, 184)),
        )
        .wrap(),
    );
    ui.add(
        egui::Label::new(
            RichText::new(v)
                .size(11.5)
                .color(Color32::from_rgb(226, 232, 240)),
        )
        .wrap(),
    );
    ui.end_row();
}

pub(super) fn paint_star(
    painter: &egui::Painter,
    center: Pos2,
    outer_r: f32,
    fill: Option<Color32>,
    stroke: Stroke,
) {
    let inner_r = outer_r * 0.42;
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * (std::f32::consts::PI / 5.0);
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        pts.push(Pos2::new(
            center.x + r * angle.cos(),
            center.y + r * angle.sin(),
        ));
    }
    if let Some(fill_col) = fill {
        let mut mesh = egui::epaint::Mesh::default();
        mesh.colored_vertex(center, fill_col);
        for &p in &pts {
            mesh.colored_vertex(p, fill_col);
        }
        for i in 0..10u32 {
            let next = (i + 1) % 10;
            mesh.add_triangle(0, 1 + i, 1 + next);
        }
        painter.add(egui::Shape::mesh(mesh));
    }
    if stroke.width > 0.0 && stroke.color != Color32::TRANSPARENT {
        painter.add(egui::Shape::closed_line(pts, stroke));
    }
}

pub(super) fn paint_focus_point_box(
    painter: &egui::Painter,
    rect: Rect,
    img_w: u32,
    img_h: u32,
    zoom: f32,
    pan_norm: Vec2,
    fp: FocusPoint,
) {
    let vp_w = rect.width().max(1.0);
    let vp_h = rect.height().max(1.0);
    let iw = img_w.max(1) as f32;
    let ih = img_h.max(1) as f32;

    let fit_scale = (vp_w / iw).min(vp_h / ih);
    let draw_w = iw * fit_scale * zoom;
    let draw_h = ih * fit_scale * zoom;

    let uv_scale_x = draw_w / vp_w;
    let uv_scale_y = draw_h / vp_h;
    let uv_off_x = 0.5 - uv_scale_x * 0.5 + pan_norm.x;
    let uv_off_y = 0.5 - uv_scale_y * 0.5 + pan_norm.y;

    let screen_uv_x = fp.norm_x * uv_scale_x + uv_off_x;
    let screen_uv_y = fp.norm_y * uv_scale_y + uv_off_y;
    let center = Pos2::new(
        rect.min.x + screen_uv_x * vp_w,
        rect.min.y + screen_uv_y * vp_h,
    );

    let box_w = fp
        .box_w
        .map(|w| w * draw_w)
        .unwrap_or_else(|| (draw_w.min(draw_h) * 0.045).clamp(22.0, 72.0));
    let box_h = fp.box_h.map(|h| h * draw_h).unwrap_or(box_w);

    let af_rect = Rect::from_center_size(center, Vec2::new(box_w, box_h));
    painter.rect_stroke(
        af_rect,
        CornerRadius::same(2),
        Stroke::new(3.0, Color32::from_rgba_unmultiplied(0, 0, 0, 170)),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        af_rect,
        CornerRadius::same(2),
        Stroke::new(1.75, Color32::from_rgb(74, 222, 128)),
        egui::StrokeKind::Outside,
    );
}

#[cfg(test)]
pub(super) fn compute_main_decode_tier(
    full_raw_demosaic: bool,
    load_full_res_on_zoom: bool,
    fit_mode: bool,
    zoom: f32,
) -> DecodeTier {
    if full_raw_demosaic {
        DecodeTier::FullRaw
    } else if load_full_res_on_zoom && !fit_mode && zoom >= 1.15 {
        DecodeTier::FullRes
    } else {
        DecodeTier::Preview
    }
}

pub(super) fn filmstrip_step_changed(prev_step_w: f32, new_step_w: f32) -> bool {
    prev_step_w > 0.0 && (prev_step_w - new_step_w).abs() > 0.5 || prev_step_w <= 0.0
}

pub(super) fn filmstrip_card_height(available_height: f32) -> f32 {
    // Reserve space for the non-floating scrollbar (~14px) + card padding so the panel remains resizable.
    (available_height - 24.0).clamp(54.0, 220.0)
}

pub(super) fn apply_group_top_n_and_single_picks(
    entries: &mut [ImageEntry],
    grouping: &GroupingResult,
    top_n: usize,
    include_ungrouped: bool,
) -> (usize, usize) {
    let pick_limit = top_n.max(1);
    let mut group_picked = 0usize;
    let mut single_picked = 0usize;
    for entry in entries.iter_mut() {
        if grouping
            .assignments
            .get(&entry.path)
            .is_some_and(|a| a.rank <= pick_limit)
        {
            entry.flag = CullFlag::Picked;
            group_picked += 1;
        } else if include_ungrouped
            && !entry.is_video
            && !grouping.assignments.contains_key(&entry.path)
        {
            entry.flag = CullFlag::Picked;
            single_picked += 1;
        }
    }
    (group_picked, single_picked)
}

pub(super) fn configure_always_visible_scrollbar(style: &mut egui::Style) {
    style.spacing.scroll.floating = false;
    style.spacing.scroll.bar_width = 10.0;
    style.spacing.scroll.dormant_background_opacity = 0.35;
    style.spacing.scroll.dormant_handle_opacity = 0.75;
    style.spacing.scroll.active_handle_opacity = 1.0;
}

pub(super) fn filmstrip_card_rect(
    strip_min: Pos2,
    vis_pos: usize,
    card_w: f32,
    card_h: f32,
    spacing: f32,
) -> Rect {
    let x = strip_min.x + vis_pos as f32 * (card_w + spacing);
    Rect::from_min_size(Pos2::new(x, strip_min.y + 3.0), Vec2::new(card_w, card_h))
}

pub(super) fn truncate_middle(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars || max_chars < 6 {
        return s.to_string();
    }
    let keep = (max_chars - 3) / 2;
    let tail = max_chars - 3 - keep;
    let head_s: String = chars[..keep].iter().collect();
    let tail_s: String = chars[chars.len() - tail..].iter().collect();
    format!("{head_s}...{tail_s}")
}

/// Truncates `s` in the middle only as much as needed to fit within `max_width` pixels.
pub(super) fn fit_text_middle(
    painter: &egui::Painter,
    s: &str,
    font_id: &FontId,
    max_width: f32,
) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    let fits = |candidate: String| -> bool {
        painter
            .layout_no_wrap(candidate, font_id.clone(), Color32::WHITE)
            .size()
            .x
            <= max_width
    };
    if fits(s.to_string()) {
        return s.to_string();
    }
    let char_count = s.chars().count();
    if char_count <= 6 {
        return s.to_string();
    }
    let mut lo = 6usize;
    let mut hi = char_count.saturating_sub(1);
    let mut best = truncate_middle(s, 6);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let candidate = truncate_middle(s, mid);
        if fits(candidate.clone()) {
            best = candidate;
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_text_middle_preserves_full_text_when_width_allows() {
        let context = egui::Context::default();
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            let font = FontId::proportional(10.5);
            let name = "DSC03475_before.jpg";
            assert_eq!(fit_text_middle(ui.painter(), name, &font, 300.0), name);

            let narrow = fit_text_middle(ui.painter(), name, &font, 75.0);
            assert!(narrow.contains("..."));
            assert!(narrow.len() < name.len());
        });
        output.textures_delta.clear();
    }
}
