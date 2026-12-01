use std::path::PathBuf;

use egui::{ColorImage, Context, Id, TextureHandle, TextureOptions, Vec2};

use crate::backend::TemplateKind;
use crate::frontend::{Dialog, UiAction};

/// Icon edge length in points. The 32x32 assets are downscaled to this size.
const ICON_SIZE: f32 = 24.0;
/// Horizontal space between neighbouring icon buttons in points.
const ICON_GAP: f32 = 12.0;

/// What clicking a button in the bar does.
#[derive(Clone, Copy)]
enum Target {
    /// Start a new page from this template right away.
    Template(TemplateKind),
    /// Open a menu of the less common page types in [`TemplateKind::MISC`].
    MiscMenu,
}

struct Entry {
    key: &'static str,
    bytes: &'static [u8],
    target: Target,
    tooltip: &'static str,
}

const ENTRIES: [Entry; 4] = [
    Entry {
        key: "player",
        bytes: include_bytes!("../../assets/playericon-32x32.png"),
        target: Target::Template(TemplateKind::Player),
        tooltip: "New player",
    },
    Entry {
        key: "nation",
        bytes: include_bytes!("../../assets/nationicon-32x32.png"),
        target: Target::Template(TemplateKind::Nation),
        tooltip: "New nation / group",
    },
    Entry {
        key: "event",
        bytes: include_bytes!("../../assets/eventicon-32x32.png"),
        target: Target::Template(TemplateKind::Event),
        tooltip: "New event",
    },
    Entry {
        key: "add",
        bytes: include_bytes!("../../assets/addicon-32x32.png"),
        target: Target::MiscMenu,
        tooltip: "Other page types",
    },
];

/// Row of icon buttons that start a new page from each template.
pub(crate) fn show(ui: &mut egui::Ui) -> UiAction {
    let mut action = UiAction::None;
    let tint = ui.visuals().text_color();
    ui.add_space(4.0);
    let style = ui.style();
    let button_width = ICON_SIZE + 2.0 * style.spacing.button_padding.x;
    let gaps = (ENTRIES.len() - 1) as f32;
    let row_width = button_width * ENTRIES.len() as f32 + ICON_GAP * gaps;
    let margin = ((ui.available_width() - row_width) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ICON_GAP;
        ui.add_space(margin);
        for entry in &ENTRIES {
            let Some(texture) = icon(ui.ctx(), entry) else {
                continue;
            };
            let image = egui::Image::new((texture.id(), Vec2::splat(ICON_SIZE))).tint(tint);
            let response = ui
                .add(egui::Button::image(image).frame(false))
                .on_hover_text(entry.tooltip);
            match entry.target {
                Target::Template(template) => {
                    if response.clicked() {
                        action = create_page(template);
                    }
                }
                Target::MiscMenu => {
                    if let Some(chosen) = misc_menu(&response) {
                        action = create_page(chosen);
                    }
                }
            }
        }
    });
    ui.add_space(4.0);
    action
}

fn create_page(template: TemplateKind) -> UiAction {
    UiAction::OpenDialog(Dialog::CreatePage {
        parent: PathBuf::new(),
        template,
        title: String::new(),
        linked_nation: None,
    })
}

/// Menu under the "add" button listing [`TemplateKind::MISC`]. Returns the page type picked.
fn misc_menu(button: &egui::Response) -> Option<TemplateKind> {
    let mut chosen = None;
    egui::Popup::menu(button).show(|ui| {
        for template in TemplateKind::MISC {
            if ui.button(template.label()).clicked() {
                chosen = Some(template);
            }
        }
    });
    chosen
}

/// Icons are black on transparent; they are stored white so the tint can match the theme.
fn icon(ctx: &Context, entry: &Entry) -> Option<TextureHandle> {
    let id = Id::new(("new_page_icon", entry.key));
    if let Some(texture) = ctx.data(|data| data.get_temp::<TextureHandle>(id)) {
        return Some(texture);
    }
    let decoded = image::load_from_memory(entry.bytes).ok()?.to_rgba8();
    let size = [decoded.width() as usize, decoded.height() as usize];
    let mut pixels = decoded.into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel[..3].fill(255);
    }
    let color_image = ColorImage::from_rgba_unmultiplied(size, &pixels);
    let texture = ctx.load_texture(
        format!("new_page_icon_{}", entry.key),
        color_image,
        TextureOptions::LINEAR,
    );
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    Some(texture)
}