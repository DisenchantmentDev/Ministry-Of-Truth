use crate::app::Application;
use crate::backend::Project;
use crate::frontend::UiAction;
use crate::frontend::aggregation;
use crate::frontend::blame_key;
use crate::frontend::dialogs;
use crate::frontend::editor;
use crate::frontend::floating;
use crate::frontend::import_view;
use crate::frontend::map_view;
use crate::frontend::new_page_bar;
use crate::frontend::session::{MainView, Session};
use crate::frontend::timeline_view;
use crate::frontend::tree;

pub(crate) fn show(ui: &mut egui::Ui, app: &mut Application) -> Vec<UiAction> {
    let mut actions = Vec::new();
    let project = app.project.take();
    if let Some(ref project) = project {
        let open_id = app.session.open.as_ref().map(|page| page.id);
        let aggregate = app.aggregation_active();
        let show_blame = app.show_blame;
        egui::Panel::left("project_tree")
            .resizable(true)
            .default_size(240.0)
            .show(ui, |ui| {
                let half = ui.available_height() * 0.5;
                if aggregate {
                    egui::Panel::bottom("aggregation_tree")
                        .resizable(true)
                        .default_size(half)
                        .show_separator_line(true)
                        .show_inside(ui, |ui| {
                            actions.extend(aggregation::show(ui, project, &app.session.sources));
                        });
                }
                egui::Panel::bottom("new_page_bar")
                    .show_separator_line(true)
                    .show_inside(ui, |ui| {
                        actions.push(new_page_bar::show(ui));
                    });
                let active_map = app.session.map.as_ref().map(|map| map.slug.as_str());
                actions.push(tree::show(
                    ui,
                    project,
                    open_id,
                    app.main_view,
                    active_map,
                    show_blame,
                ));
            });
        egui::Panel::bottom("status").show(ui, |ui| {
            let status = if app.session.status.is_empty() {
                " "
            } else {
                app.session.status.as_str()
            };
            ui.label(egui::RichText::new(status).small().weak());
        });
        egui::CentralPanel::default().show(ui, |ui| {
            actions.push(central(
                ui,
                project,
                &mut app.session,
                app.main_view,
                app.show_blame,
            ));
        });
        actions.extend(floating::show(
            ui,
            project,
            &mut app.session.floating,
            app.show_blame,
        ));
        actions.extend(import_view::show_windows(ui, project, &mut app.session));
        if app.show_blame_key && !blame_key::show(ui, project, &app.session.sources) {
            actions.push(UiAction::SetBlameKey(false));
        }
        actions.push(dialogs::show(ui, &mut app.session.dialog));
    }
    app.project = project;
    actions
}

fn central(
    ui: &mut egui::Ui,
    project: &Project,
    session: &mut Session,
    main_view: MainView,
    show_blame: bool,
) -> UiAction {
    match main_view {
        MainView::Timeline => timeline_view::show(ui, project),
        MainView::Map => map_view::show(ui, project, session),
        MainView::Page => show_page(ui, project, session, show_blame),
    }
}

fn show_page(
    ui: &mut egui::Ui,
    project: &Project,
    session: &mut Session,
    show_blame: bool,
) -> UiAction {
    let Session {
        open,
        mode,
        nation_tab,
        cache,
        live_markdown,
        ..
    } = session;
    let Some(open) = open.as_mut() else {
        ui.centered_and_justified(|ui| {
            ui.label(egui::RichText::new("Select a page from the tree").weak());
        });
        return UiAction::None;
    };
    editor::show(
        ui,
        project,
        open,
        mode,
        nation_tab,
        cache,
        live_markdown,
        show_blame,
    )
}
