use crate::backend::{Project, same_folder};
use crate::frontend::UiAction;
use crate::frontend::session::{ImportSelection, Session};

/// External pages open over the base editor so the two can be compared.
pub(crate) fn show_windows(
    ui: &mut egui::Ui,
    project: &Project,
    session: &mut Session,
) -> Vec<UiAction> {
    let mut actions = Vec::new();
    let labels: Vec<String> = session
        .imports
        .iter()
        .map(|selection| window_title(session, selection))
        .collect();
    let mut closed = Vec::new();
    for (index, selection) in session.imports.iter_mut().enumerate() {
        let exists = project.has_relative(&selection.relative);
        let mut open = true;
        let title = egui::RichText::new(labels[index].clone()).text_style(egui::TextStyle::Button);
        let frame = egui::Frame::window(ui.style()).inner_margin(egui::Margin::symmetric(8, 2));
        egui::Window::new(title)
            .id(egui::Id::new((
                "import_float",
                selection.source_root.clone(),
                selection.page_id,
            )))
            .frame(frame)
            .open(&mut open)
            .resizable(true)
            .default_size([520.0, 420.0])
            .min_width(280.0)
            .min_height(200.0)
            .show(ui.ctx(), |ui| {
                if let Some(action) = show_body(ui, selection, exists) {
                    actions.push(action);
                }
            });
        if !open {
            closed.push((selection.source_root.clone(), selection.page_id));
        }
    }
    if !closed.is_empty() {
        session.imports.retain(|selection| {
            !closed
                .iter()
                .any(|(root, id)| selection.page_id == *id && same_folder(&selection.source_root, root))
        });
    }
    actions
}

fn window_title(session: &Session, selection: &ImportSelection) -> String {
    let source_name = session
        .sources
        .iter()
        .find(|source| same_folder(&source.path, &selection.source_root))
        .and_then(|source| source.project.as_ref())
        .map(|source| source.meta.name.clone())
        .unwrap_or_else(|| "Imported project".to_owned());
    format!("{source_name} — {}", selection.relative.display())
}

/// Line picker for one external page. `Some` is an import action to run.
fn show_body(ui: &mut egui::Ui, selection: &mut ImportSelection, exists: bool) -> Option<UiAction> {
    let mut action = None;
    ui.label(
        egui::RichText::new(selection.relative.display().to_string())
            .small()
            .weak(),
    );
    ui.add_space(4.0);
    if exists {
        ui.horizontal(|ui| {
            if ui.button("Select all").clicked() {
                selection.checked.fill(true);
            }
            if ui.button("Clear").clicked() {
                selection.checked.fill(false);
            }
            let any = selection.checked.iter().any(|checked| *checked);
            if ui
                .add_enabled(any, egui::Button::new("Append selected lines"))
                .clicked()
            {
                let lines = checked_lines(selection);
                action = Some(UiAction::AppendImportedLines {
                    source_root: selection.source_root.clone(),
                    page_id: selection.page_id,
                    lines,
                });
            }
        });
        ui.label(
            egui::RichText::new("Checked lines are added to the end of your page.")
                .small()
                .weak(),
        );
    } else if ui.button("Add to project").clicked() {
        action = Some(UiAction::ImportExternalPage {
            source_root: selection.source_root.clone(),
            page_id: selection.page_id,
        });
    }
    ui.add_space(8.0);

    egui::ScrollArea::both()
        .id_salt((
            "import_lines",
            selection.page_id,
            selection.source_root.display().to_string(),
        ))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if selection.lines.is_empty() {
                ui.label(egui::RichText::new("This page has no body text.").weak());
            }
            for (index, line) in selection.lines.iter().enumerate() {
                ui.horizontal(|ui| {
                    if exists
                        && let Some(checked) = selection.checked.get_mut(index)
                    {
                        ui.checkbox(checked, "");
                    }
                    let shown = if line.is_empty() { " " } else { line.as_str() };
                    ui.label(egui::RichText::new(shown).monospace());
                });
            }
        });
    action
}

fn checked_lines(selection: &ImportSelection) -> Vec<usize> {
    selection
        .checked
        .iter()
        .enumerate()
        .filter(|(_, checked)| **checked)
        .map(|(index, _)| index)
        .collect()
}
