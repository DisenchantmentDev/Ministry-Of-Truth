use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::backend::{
    AggregateStatus, BlameFile, BlameMark, MIXED_BLAME_COLOR, PageSummary, Project, TemplateKind,
};
use crate::frontend::session::MainView;
use crate::frontend::{Dialog, ImportMapForm, UiAction};

/// File is not in the base project yet.
pub(crate) const AGGREGATE_MISSING: egui::Color32 = egui::Color32::from_rgb(70, 150, 90);
/// The same path exists in both projects, and the page content differs.
pub(crate) const AGGREGATE_DIFFERENT: egui::Color32 = egui::Color32::from_rgb(196, 140, 50);
/// Title, structured fields, and body match the base page.
pub(crate) const AGGREGATE_SAME: egui::Color32 = egui::Color32::from_rgb(150, 150, 150);

#[derive(Debug, Clone)]
struct TreeNode {
    name: String,
    is_dir: bool,
    page_id: Option<Uuid>,
    /// Relative path of this node's page file, when it has one.
    page_rel: Option<PathBuf>,
    create_in: PathBuf,
    folder: PathBuf,
    children: Vec<TreeNode>,
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    project: &Project,
    open_id: Option<Uuid>,
    main_view: MainView,
    active_map: Option<&str>,
    show_blame: bool,
) -> UiAction {
    let mut action = UiAction::None;
    if ui
        .selectable_label(main_view == MainView::Timeline, "Timeline")
        .clicked()
    {
        action = UiAction::ShowTimeline;
    }
    action = merge(action, maps_section(ui, project, main_view, active_map));
    ui.separator();
    for warning in &project.warnings {
        ui.colored_label(ui.visuals().warn_fg_color, warning);
    }
    let tree = build_tree(project);
    merge(
        action,
        show_node(
            ui,
            &tree,
            &TreeView {
                open_id,
                page_view: main_view == MainView::Page,
                show_blame,
                blame: &project.blame,
            },
            0,
        ),
    )
}

struct TreeView<'a> {
    open_id: Option<Uuid>,
    page_view: bool,
    show_blame: bool,
    blame: &'a BlameFile,
}

fn maps_section(
    ui: &mut egui::Ui,
    project: &Project,
    main_view: MainView,
    active_map: Option<&str>,
) -> UiAction {
    let mut action = UiAction::None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Maps").strong());
        if ui
            .small_button("Import")
            .on_hover_text("Import a Xaero's map image")
            .clicked()
        {
            action = UiAction::OpenDialog(Dialog::ImportMap(ImportMapForm::default()));
        }
    });
    for map in project.maps() {
        let selected = main_view == MainView::Map && active_map == Some(map.slug.as_str());
        let response = ui.selectable_label(selected, &map.meta.name);
        if response.clicked() {
            action = UiAction::ShowMap(map.slug.clone());
        }
        response.context_menu(|ui| {
            if ui.button("Delete").clicked() {
                action = UiAction::OpenDialog(Dialog::DeleteMap {
                    slug: map.slug.clone(),
                    name: map.meta.name.clone(),
                });
            }
        });
    }
    action
}

/// Root event name is largest; top-level folders are mid-size; deeper rows share one floor size.
fn label_size(depth: u8) -> f32 {
    match depth {
        0 => 22.0,
        1 => 16.0,
        _ => 14.0,
    }
}

fn show_node(ui: &mut egui::Ui, node: &TreeNode, view: &TreeView<'_>, depth: u8) -> UiAction {
    if node.is_dir {
        show_dir(ui, node, view, depth)
    } else {
        show_file(ui, node, view, depth)
    }
}

fn show_dir(ui: &mut egui::Ui, node: &TreeNode, view: &TreeView<'_>, depth: u8) -> UiAction {
    let mut action = UiAction::None;
    let id = ui.id().with(&node.folder);
    let selected = view.page_view && node.page_id.is_some() && node.page_id == view.open_id;
    let mut header_action = UiAction::None;
    let label = egui::RichText::new(&node.name).size(label_size(depth));
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
        .show_header(ui, |ui| {
            ui.horizontal(|ui| {
                blame_swatch(ui, view, node.page_id);
                let response = ui.selectable_label(selected, label);
                header_action = menu_action(&response, node);
                if header_action.is_none() && response.clicked() {
                    header_action = open_node(node);
                }
            });
        })
        .body(|ui| {
            let child_depth = depth.saturating_add(1);
            for child in &node.children {
                let next = show_node(ui, child, view, child_depth);
                action = merge(std::mem::replace(&mut action, UiAction::None), next);
            }
        });
    merge(header_action, action)
}

fn show_file(ui: &mut egui::Ui, node: &TreeNode, view: &TreeView<'_>, depth: u8) -> UiAction {
    let selected = view.page_view && node.page_id == view.open_id;
    let label = egui::RichText::new(&node.name).size(label_size(depth));
    let mut action = UiAction::None;
    ui.horizontal(|ui| {
        blame_swatch(ui, view, node.page_id);
        let response = ui.selectable_label(selected, label);
        action = menu_action(&response, node);
        if action.is_none() && response.clicked() {
            action = open_node(node);
        }
    });
    action
}

fn blame_swatch(ui: &mut egui::Ui, view: &TreeView<'_>, page_id: Option<Uuid>) {
    if !view.show_blame {
        return;
    }
    let mark = page_id
        .map(|id| view.blame.mark(id))
        .unwrap_or(BlameMark::None);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    let (color, tip) = match &mark {
        BlameMark::One(author) => (
            Some(egui::Color32::from_rgb(
                author.rgb()[0],
                author.rgb()[1],
                author.rgb()[2],
            )),
            Some(author.name.clone()),
        ),
        BlameMark::Mixed => {
            let names = page_id
                .map(|id| view.blame.page_authors(id))
                .unwrap_or_default();
            let tip = if names.is_empty() {
                "Several authors".to_owned()
            } else {
                names
                    .into_iter()
                    .map(|author| author.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            (
                Some(egui::Color32::from_rgb(
                    MIXED_BLAME_COLOR[0],
                    MIXED_BLAME_COLOR[1],
                    MIXED_BLAME_COLOR[2],
                )),
                Some(tip),
            )
        }
        BlameMark::None => (None, None),
    };
    if let Some(color) = color {
        ui.painter().rect_filled(rect, 2.0, color);
    }
    if let Some(tip) = tip {
        response.on_hover_text(tip);
    }
}

fn open_node(node: &TreeNode) -> UiAction {
    if let Some(id) = node.page_id {
        UiAction::OpenPage(id)
    } else if node.is_dir {
        UiAction::OpenFolder(node.folder.clone())
    } else {
        UiAction::None
    }
}

fn menu_action(response: &egui::Response, node: &TreeNode) -> UiAction {
    let mut action = UiAction::None;
    response.context_menu(|ui| {
        action = node_menu(ui, node);
    });
    action
}

fn node_menu(ui: &mut egui::Ui, node: &TreeNode) -> UiAction {
    let mut action = UiAction::None;
    if let Some(id) = node.page_id {
        if ui.button("Open in window").clicked() {
            action = UiAction::OpenFloating(id);
        }
    }
    if ui.button("New note").clicked() {
        action = create_page_dialog(node, TemplateKind::Note);
    }
    if ui.button("New folder").clicked() {
        action = UiAction::OpenDialog(Dialog::CreateFolder {
            parent: node.create_in.clone(),
            name: String::new(),
        });
    }
    ui.menu_button("New from template", |ui| {
        for template in TemplateKind::MENU {
            if ui.button(template.label()).clicked() {
                action = create_page_dialog(node, template);
            }
        }
    });
    if node.is_dir && !node.folder.as_os_str().is_empty() {
        if ui.button("Rename").clicked() {
            action = UiAction::OpenDialog(Dialog::RenameFolder {
                dir: node.folder.clone(),
                name: node.name.clone(),
            });
        }
        if ui.button("Delete").clicked() {
            action = UiAction::OpenDialog(Dialog::DeleteFolder {
                dir: node.folder.clone(),
            });
        }
    }
    if !node.is_dir {
        if let Some(id) = node.page_id {
            if ui.button("Rename").clicked() {
                action = UiAction::OpenDialog(Dialog::RenamePage {
                    id,
                    title: node.name.clone(),
                });
            }
            if ui.button("Delete").clicked() {
                action = UiAction::OpenDialog(Dialog::DeletePage {
                    id,
                    title: node.name.clone(),
                });
            }
        }
    }
    action
}

fn create_page_dialog(node: &TreeNode, template: TemplateKind) -> UiAction {
    UiAction::OpenDialog(Dialog::CreatePage {
        parent: node.create_in.clone(),
        template,
        title: String::new(),
        linked_nation: None,
    })
}

fn merge(current: UiAction, next: UiAction) -> UiAction {
    if current.is_none() { next } else { current }
}

trait ActionNone {
    fn is_none(&self) -> bool;
}

impl ActionNone for UiAction {
    fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }
}

fn build_tree(project: &Project) -> TreeNode {
    let mut root = TreeNode {
        name: project.meta.name.clone(),
        is_dir: true,
        page_id: None,
        page_rel: None,
        create_in: PathBuf::new(),
        folder: PathBuf::new(),
        children: Vec::new(),
    };
    for page in project.pages() {
        insert(&mut root, &project.relative(&page.path), page);
    }
    sort_tree(&mut root);
    root
}

fn insert(node: &mut TreeNode, relative: &Path, page: &PageSummary) {
    let comps: Vec<String> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    insert_comps(node, &comps, page, relative);
}

fn insert_comps(node: &mut TreeNode, comps: &[String], page: &PageSummary, relative: &Path) {
    let Some((head, tail)) = comps.split_first() else {
        return;
    };
    if tail.is_empty() {
        attach_file(node, head, page, relative);
        return;
    }
    let child_folder = node.folder.join(head);
    let index = dir_child(node, head, &child_folder);
    insert_comps(&mut node.children[index], tail, page, relative);
}

fn attach_file(node: &mut TreeNode, name: &str, page: &PageSummary, relative: &Path) {
    if name == "index.md" {
        node.page_id = Some(page.frontmatter.id);
        node.page_rel = Some(relative.to_path_buf());
        return;
    }
    node.children.push(TreeNode {
        name: page.frontmatter.title.clone(),
        is_dir: false,
        page_id: Some(page.frontmatter.id),
        page_rel: Some(relative.to_path_buf()),
        create_in: node.folder.clone(),
        folder: PathBuf::new(),
        children: Vec::new(),
    });
}

fn dir_child(node: &mut TreeNode, name: &str, folder: &Path) -> usize {
    if let Some(index) = node
        .children
        .iter()
        .position(|child| child.is_dir && child.name == name)
    {
        return index;
    }
    node.children.push(TreeNode {
        name: name.to_owned(),
        is_dir: true,
        page_id: None,
        page_rel: None,
        create_in: folder.to_path_buf(),
        folder: folder.to_path_buf(),
        children: Vec::new(),
    });
    node.children.len() - 1
}

fn sort_tree(node: &mut TreeNode) {
    node.children.sort_by(|left, right| {
        right
            .is_dir
            .cmp(&left.is_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    for child in &mut node.children {
        sort_tree(child);
    }
}

/// Read-only tree of an imported project. Rows are green when the base project
/// has no file at that path, amber when the page differs, and gray when it matches.
pub(crate) fn show_external(ui: &mut egui::Ui, source: &Project, base: &Project) -> UiAction {
    let tree = build_tree(source);
    show_external_node(ui, &tree, source, base, 0)
}

fn show_external_node(
    ui: &mut egui::Ui,
    node: &TreeNode,
    source: &Project,
    base: &Project,
    depth: u8,
) -> UiAction {
    if node.is_dir {
        show_external_dir(ui, node, source, base, depth)
    } else {
        show_external_file(ui, node, source, base, depth)
    }
}

fn external_label(
    node: &TreeNode,
    source: &Project,
    base: &Project,
    depth: u8,
) -> egui::RichText {
    let mut label = egui::RichText::new(&node.name).size(label_size(depth));
    if let Some(relative) = &node.page_rel {
        let color = match base.aggregate_status(source, relative) {
            AggregateStatus::Missing => AGGREGATE_MISSING,
            AggregateStatus::Different => AGGREGATE_DIFFERENT,
            AggregateStatus::Same => AGGREGATE_SAME,
        };
        label = label.color(color);
    }
    label
}

fn show_external_dir(
    ui: &mut egui::Ui,
    node: &TreeNode,
    source: &Project,
    base: &Project,
    depth: u8,
) -> UiAction {
    let mut action = UiAction::None;
    let id = ui.id().with(&source.root).with(&node.folder);
    let mut header_action = UiAction::None;
    let label = external_label(node, source, base, depth);
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
        .show_header(ui, |ui| {
            ui.horizontal(|ui| {
                if depth == 0
                    && let Some(author) = &source.meta.author
                {
                    color_swatch(ui, author.rgb(), &author.name);
                }
                let response = ui.selectable_label(false, label);
                header_action = external_menu(&response, node, source, base, depth == 0);
                if header_action.is_none() && response.clicked() {
                    header_action = preview_node(node, &source.root);
                }
            });
        })
        .body(|ui| {
            let child_depth = depth.saturating_add(1);
            for child in &node.children {
                let next = show_external_node(ui, child, source, base, child_depth);
                action = merge(std::mem::replace(&mut action, UiAction::None), next);
            }
        });
    merge(header_action, action)
}

fn show_external_file(
    ui: &mut egui::Ui,
    node: &TreeNode,
    source: &Project,
    base: &Project,
    depth: u8,
) -> UiAction {
    let label = external_label(node, source, base, depth);
    let response = ui.selectable_label(false, label);
    let mut action = external_menu(&response, node, source, base, false);
    if action.is_none() && response.clicked() {
        action = preview_node(node, &source.root);
    }
    action
}

fn preview_node(node: &TreeNode, source_root: &Path) -> UiAction {
    let Some(page_id) = node.page_id else {
        return UiAction::None;
    };
    UiAction::PreviewExternal {
        source_root: source_root.to_path_buf(),
        page_id,
    }
}

fn external_menu(
    response: &egui::Response,
    node: &TreeNode,
    source: &Project,
    base: &Project,
    is_root: bool,
) -> UiAction {
    let mut action = UiAction::None;
    response.context_menu(|ui| {
        if let Some(page_id) = node.page_id {
            let exists = node
                .page_rel
                .as_ref()
                .is_some_and(|relative| base.has_relative(relative));
            if exists {
                if ui.button("Choose lines").clicked() {
                    action = UiAction::PreviewExternal {
                        source_root: source.root.clone(),
                        page_id,
                    };
                }
            } else if ui.button("Add to project").clicked() {
                action = UiAction::ImportExternalPage {
                    source_root: source.root.clone(),
                    page_id,
                };
            }
        }
        if is_root && ui.button("Remove project").clicked() {
            action = UiAction::RemoveAggregationSource(source.root.clone());
        }
    });
    action
}

fn color_swatch(ui: &mut egui::Ui, color: [u8; 3], name: &str) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        2.0,
        egui::Color32::from_rgb(color[0], color[1], color[2]),
    );
    response.on_hover_text(name);
}
