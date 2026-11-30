use crate::backend::{Author, BlameMark, MIXED_BLAME_COLOR, Project};
use crate::frontend::session::AggregationSource;

/// Floating color key. Returns false when the user closes the window.
pub(crate) fn show(ui: &mut egui::Ui, project: &Project, sources: &[AggregationSource]) -> bool {
    let authors = legend(project, sources);
    let mixed = project
        .blame
        .pages
        .keys()
        .any(|id| project.blame.mark(*id) == BlameMark::Mixed);
    let mut open = true;
    let mut frame = egui::Frame::window(ui.style());
    frame.fill = frame.fill.gamma_multiply(0.45);
    frame.stroke.color = frame.stroke.color.gamma_multiply(0.65);
    frame.shadow = egui::Shadow::NONE;
    // Same short bar as floating pages: button-sized title, tight vertical margin.
    frame.inner_margin = egui::Margin::symmetric(8, 2);
    let title = egui::RichText::new("Blame key").text_style(egui::TextStyle::Button);
    let screen = ui.ctx().content_rect();
    egui::Window::new(title)
        .id(egui::Id::new("blame_key"))
        .frame(frame)
        .open(&mut open)
        .resizable(true)
        .collapsible(false)
        .title_bar(true)
        .default_pos(egui::pos2(screen.right() - 190.0, screen.top() + 16.0))
        .default_width(168.0)
        .min_width(140.0)
        .max_height(240.0)
        .scroll([false, true])
        .show(ui.ctx(), |ui| {
            if authors.is_empty() && !mixed {
                ui.label(egui::RichText::new("No one has been attributed yet.").weak());
                return;
            }
            for author in &authors {
                author_row(ui, author.rgb(), &author.name);
            }
            if mixed {
                if !authors.is_empty() {
                    ui.add_space(4.0);
                }
                author_row(ui, MIXED_BLAME_COLOR, "Several authors");
            }
        });
    open
}

fn legend(project: &Project, sources: &[AggregationSource]) -> Vec<Author> {
    let mut authors = Vec::new();
    remember(&mut authors, project.meta.author.clone());
    for author in project.blame.authors() {
        remember(&mut authors, Some(author));
    }
    for source in sources {
        let Some(imported) = &source.project else {
            continue;
        };
        remember(&mut authors, imported.meta.author.clone());
        for author in imported.blame.authors() {
            remember(&mut authors, Some(author));
        }
    }
    authors.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.color.cmp(&right.color))
    });
    authors
}

fn remember(authors: &mut Vec<Author>, author: Option<Author>) {
    if let Some(author) = author
        && !authors.contains(&author)
    {
        authors.push(author);
    }
}

fn author_row(ui: &mut egui::Ui, color: [u8; 3], name: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
        ui.painter().rect_filled(
            rect,
            2.0,
            egui::Color32::from_rgb(color[0], color[1], color[2]),
        );
        ui.label(name);
    });
}
