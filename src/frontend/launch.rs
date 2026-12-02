use std::path::Path;

use egui::{
    Color32, ColorImage, Context, Id, Rect, TextureHandle, TextureOptions, Vec2, pos2,
};

use crate::backend::DEFAULT_AUTHOR_COLOR;
use crate::frontend::UiAction;
use crate::frontend::action::Dialog;
use crate::frontend::files::pick_folder;
use crate::frontend::session::Session;

const TITLE_SIZE: f32 = 36.0;
const LOGO_SIZE: f32 = 52.0;
const BUTTON_HEIGHT: f32 = 36.0;
const BUTTON_WIDTH: f32 = 180.0;
const BUTTON_GAP: f32 = 16.0;
/// Background GIF opacity (0–255).
const BACKGROUND_ALPHA: u8 = 50;
/// Fraction of the shorter viewport edge used by the eye (leaves empty margin).
const BACKGROUND_VIEWPORT_FRACTION: f32 = 0.55;
/// Matches the GIF matte so empty margins blend with the eye.
const LANDING_BG: Color32 = Color32::from_rgb(0x1b, 0x14, 0x16);
/// Playback rate relative to the GIF's authored frame delays.
const PLAYBACK_SPEED: f64 = 3.0;

const LOGO_BYTES: &[u8] = include_bytes!("../../assets/Imperia_Eagle.png");

mod eye_atlas {
    include!(concat!(env!("OUT_DIR"), "/eye_atlas_inc.rs"));
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    session: &mut Session,
    last_project: Option<&Path>,
) -> UiAction {
    let mut action = UiAction::None;
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(LANDING_BG))
        .show_inside(ui, |ui| {
            paint_background(ui);
            let content_height = LOGO_SIZE + 28.0 + BUTTON_HEIGHT;
            let top = ((ui.available_height() - content_height) * 0.42).max(24.0);
            ui.add_space(top);
            ui.vertical_centered(|ui| {
                title_row(ui);
                ui.add_space(28.0);
                action = buttons(ui, last_project);
                if !session.status.is_empty() {
                    ui.add_space(16.0);
                    ui.colored_label(ui.visuals().warn_fg_color, &session.status);
                }
            });
        });
    action
}

fn title_row(ui: &mut egui::Ui) {
    let Some(logo) = logo_texture(ui.ctx()) else {
        ui.label(egui::RichText::new("Ministry of Truth").size(TITLE_SIZE).strong());
        return;
    };
    let row_width = LOGO_SIZE + ui.spacing().item_spacing.x + estimated_title_width(ui);
    let margin = ((ui.available_width() - row_width) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(margin);
        ui.add(egui::Image::new((logo.id(), Vec2::splat(LOGO_SIZE))));
        ui.add(
            egui::Label::new(
                egui::RichText::new("Ministry of Truth")
                    .size(TITLE_SIZE)
                    .strong(),
            )
            .selectable(false),
        );
    });
}

fn estimated_title_width(ui: &egui::Ui) -> f32 {
    let font = egui::FontId::proportional(TITLE_SIZE);
    ui.ctx().fonts_mut(|fonts| {
        fonts
            .layout_no_wrap("Ministry of Truth".to_owned(), font, Color32::WHITE)
            .size()
            .x
    })
}

fn buttons(ui: &mut egui::Ui, last_project: Option<&Path>) -> UiAction {
    let mut action = UiAction::None;
    let reopen = last_project.filter(|path| path.join("project.json").is_file());
    let reopen_label = reopen
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .map_or_else(
            || "Reopen last project".to_owned(),
            |name| format!("Reopen {name}"),
        );

    let row_width = BUTTON_WIDTH * 3.0 + BUTTON_GAP * 2.0;
    let margin = ((ui.available_width() - row_width) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = BUTTON_GAP;
        ui.add_space(margin);
        if landing_button(ui, "Create project").clicked() {
            action = UiAction::OpenDialog(Dialog::CreateProject {
                name: String::new(),
                date: String::new(),
                author_name: String::new(),
                author_color: DEFAULT_AUTHOR_COLOR,
                error: String::new(),
            });
        }
        if landing_button(ui, "Open project folder").clicked() {
            if let Some(folder) = pick_folder() {
                action = UiAction::OpenProject(folder);
            }
        }
        if ui
            .add_enabled(
                reopen.is_some(),
                egui::Button::new(reopen_label).min_size(Vec2::new(BUTTON_WIDTH, BUTTON_HEIGHT)),
            )
            .clicked()
        {
            if let Some(path) = reopen {
                action = UiAction::OpenProject(path.to_path_buf());
            }
        }
    });
    action
}

fn landing_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add_sized([BUTTON_WIDTH, BUTTON_HEIGHT], egui::Button::new(text))
}

fn logo_texture(ctx: &Context) -> Option<TextureHandle> {
    let id = Id::new("landing_logo");
    if let Some(texture) = ctx.data(|data| data.get_temp::<TextureHandle>(id)) {
        return Some(texture);
    }
    let decoded = image::load_from_memory(LOGO_BYTES).ok()?.to_rgba8();
    let size = [decoded.width() as usize, decoded.height() as usize];
    let color_image = ColorImage::from_rgba_unmultiplied(size, &decoded.into_raw());
    let texture = ctx.load_texture("landing_logo", color_image, TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    Some(texture)
}

fn paint_background(ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    let Some((texture, uv, frame_size)) = background_sprite(ui.ctx()) else {
        return;
    };
    if frame_size.x <= 0.0 || frame_size.y <= 0.0 {
        return;
    }
    // Sit in the center with empty margin; never stretch to cover the viewport.
    let max_edge = rect.width().min(rect.height()) * BACKGROUND_VIEWPORT_FRACTION;
    let scale = max_edge / frame_size.x.max(frame_size.y);
    let drawn = frame_size * scale;
    let image_rect = Rect::from_center_size(rect.center(), drawn);
    ui.painter().image(
        texture.id(),
        image_rect,
        uv,
        Color32::from_white_alpha(BACKGROUND_ALPHA),
    );
}

#[derive(Clone)]
struct EyeAtlas {
    pages: Vec<TextureHandle>,
    page_sizes: Vec<[usize; 2]>,
    frame_w: f32,
    frame_h: f32,
    columns: u32,
    frames_per_page: u32,
    delays_ms: Vec<u32>,
    total_ms: u32,
}

fn background_sprite(ctx: &Context) -> Option<(TextureHandle, Rect, Vec2)> {
    let id = Id::new("landing_eye_atlas");
    if ctx.data(|data| data.get_temp::<EyeAtlas>(id).is_none()) {
        let atlas = load_eye_atlas(ctx)?;
        ctx.data_mut(|data| data.insert_temp(id, atlas));
    }

    let time_ms = ctx.input(|input| input.time) * 1000.0 * PLAYBACK_SPEED;
    let (texture, uv, frame_size) = ctx.data_mut(|data| {
        let atlas: &mut EyeAtlas =
            data.get_temp_mut_or_insert_with(id, || unreachable!("eye atlas inserted above"));
        let (index, _) = frame_at_time(&atlas.delays_ms, atlas.total_ms, time_ms);
        let page = (index as u32) / atlas.frames_per_page;
        let local = (index as u32) % atlas.frames_per_page;
        let col = local % atlas.columns;
        let row = local / atlas.columns;
        let page_size = atlas.page_sizes[page as usize];
        let atlas_w = page_size[0] as f32;
        let atlas_h = page_size[1] as f32;
        // Inset half a texel so LINEAR filtering does not bleed into neighbors.
        let inset_u = 0.5 / atlas_w;
        let inset_v = 0.5 / atlas_h;
        let uv = Rect::from_min_max(
            pos2(
                (col as f32 * atlas.frame_w) / atlas_w + inset_u,
                (row as f32 * atlas.frame_h) / atlas_h + inset_v,
            ),
            pos2(
                ((col + 1) as f32 * atlas.frame_w) / atlas_w - inset_u,
                ((row + 1) as f32 * atlas.frame_h) / atlas_h - inset_v,
            ),
        );
        (
            atlas.pages[page as usize].clone(),
            uv,
            Vec2::new(atlas.frame_w, atlas.frame_h),
        )
    });
    // Continuous repaint keeps UV animation locked to display refresh; frame
    // choice still follows the GIF's baked delay table via wall-clock time.
    ctx.request_repaint();
    Some((texture, uv, frame_size))
}

fn frame_at_time(delays_ms: &[u32], total_ms: u32, time_ms: f64) -> (usize, f64) {
    if delays_ms.is_empty() || total_ms == 0 {
        return (0, 33.0);
    }
    let mut remaining = time_ms.rem_euclid(f64::from(total_ms));
    for (index, delay_ms) in delays_ms.iter().enumerate() {
        let delay = f64::from(*delay_ms);
        if remaining < delay {
            return (index, delay - remaining);
        }
        remaining -= delay;
    }
    (0, f64::from(delays_ms[0]))
}

fn load_eye_atlas(ctx: &Context) -> Option<EyeAtlas> {
    let meta = parse_meta(eye_atlas::META)?;
    if eye_atlas::PAGES.len() != meta.page_count as usize {
        return None;
    }
    let mut pages = Vec::with_capacity(eye_atlas::PAGES.len());
    let mut page_sizes = Vec::with_capacity(eye_atlas::PAGES.len());
    for (index, bytes) in eye_atlas::PAGES.iter().enumerate() {
        let decoded = image::load_from_memory(bytes).ok()?.to_rgba8();
        let size = [decoded.width() as usize, decoded.height() as usize];
        let image = ColorImage::from_rgba_unmultiplied(size, decoded.as_raw());
        let texture = ctx.load_texture(
            format!("landing_eye_atlas_{index}"),
            image,
            TextureOptions::LINEAR,
        );
        pages.push(texture);
        page_sizes.push(size);
    }
    Some(EyeAtlas {
        pages,
        page_sizes,
        frame_w: meta.frame_w as f32,
        frame_h: meta.frame_h as f32,
        columns: meta.columns,
        frames_per_page: meta.frames_per_page,
        delays_ms: meta.delays,
        total_ms: meta.total_ms,
    })
}

struct AtlasMeta {
    frame_w: u32,
    frame_h: u32,
    columns: u32,
    frames_per_page: u32,
    page_count: u32,
    delays: Vec<u32>,
    total_ms: u32,
}

fn parse_meta(bytes: &[u8]) -> Option<AtlasMeta> {
    if bytes.len() < 32 || &bytes[..4] != b"MOTB" {
        return None;
    }
    let frame_w = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    let frame_h = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    let columns = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
    let frames_per_page = u32::from_le_bytes(bytes[16..20].try_into().ok()?);
    let frame_count = u32::from_le_bytes(bytes[20..24].try_into().ok()?);
    let page_count = u32::from_le_bytes(bytes[24..28].try_into().ok()?);
    let total_ms = u32::from_le_bytes(bytes[28..32].try_into().ok()?);
    if frame_w == 0
        || frame_h == 0
        || columns == 0
        || frames_per_page == 0
        || frame_count == 0
        || page_count == 0
    {
        return None;
    }
    let delay_bytes = frame_count as usize * 4;
    let header_end = 32 + delay_bytes;
    if bytes.len() < header_end {
        return None;
    }
    let mut delays = Vec::with_capacity(frame_count as usize);
    for chunk in bytes[32..header_end].chunks_exact(4) {
        delays.push(u32::from_le_bytes(chunk.try_into().ok()?));
    }
    Some(AtlasMeta {
        frame_w,
        frame_h,
        columns,
        frames_per_page,
        page_count,
        delays,
        total_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::{frame_at_time, parse_meta, eye_atlas, PLAYBACK_SPEED};

    #[test]
    fn baked_atlas_meta_matches_pages() {
        let meta = parse_meta(eye_atlas::META).expect("meta parses");
        assert!(meta.delays.len() > 1);
        assert_eq!(meta.frame_w, 720);
        assert_eq!(meta.frame_h, 720);
        assert_eq!(eye_atlas::PAGES.len(), meta.page_count as usize);
        assert!(PLAYBACK_SPEED > 1.0);
        let (first, _) = frame_at_time(&meta.delays, meta.total_ms, 0.0);
        let (looped, _) = frame_at_time(&meta.delays, meta.total_ms, f64::from(meta.total_ms));
        assert_eq!(first, 0);
        assert_eq!(looped, 0);
    }
}
