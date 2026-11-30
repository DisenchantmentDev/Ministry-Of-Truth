use crate::backend::Project;
use crate::frontend::UiAction;
use crate::frontend::files::pick_folder;
use crate::frontend::session::AggregationSource;
use crate::frontend::tree::{self, AGGREGATE_DIFFERENT, AGGREGATE_MISSING, AGGREGATE_SAME};

/// Bottom half of the project tree: other projects being aggregated in.
pub(crate) fn show(
    ui: &mut egui::Ui,
    base: &Project,
    sources: &[AggregationSource],
) -> Vec<UiAction> {
    let mut actions = Vec::new();
    ui.label(egui::RichText::new("Imported projects").strong());
    ui.horizontal(|ui| {
        ui.colored_label(AGGREGATE_MISSING, "New");
        ui.label(egui::RichText::new("·").weak());
        ui.colored_label(AGGREGATE_DIFFERENT, "Different");
        ui.label(egui::RichText::new("·").weak());
        ui.colored_label(AGGREGATE_SAME, "Same");
    });
    if ui.button("Add project").clicked()
        && let Some(folder) = pick_folder()
    {
        actions.push(UiAction::AddAggregationSource(folder));
    }
    egui::ScrollArea::vertical()
        .id_salt("aggregation_sources")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if sources.is_empty() {
                ui.label(egui::RichText::new("Add a project folder to compare its pages.").weak());
            }
            for source in sources {
                if let Some(error) = &source.error {
                    ui.label(path_label(&source.path));
                    ui.colored_label(ui.visuals().warn_fg_color, error);
                    if ui.button("Remove project").clicked() {
                        actions.push(UiAction::RemoveAggregationSource(source.path.clone()));
                    }
                    ui.separator();
                    continue;
                }
                let Some(project) = &source.project else {
                    continue;
                };
                let next = tree::show_external(ui, project, base);
                if !matches!(next, UiAction::None) {
                    actions.push(next);
                }
                ui.separator();
            }
        });
    actions
}

fn path_label(path: &std::path::Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project")
        .to_owned()
}
