use std::path::{Path, PathBuf};

use eframe::egui::Context;
use egui::{FontFamily, FontId, TextStyle};
use uuid::Uuid;

use crate::backend::{
    Author, DEFAULT_AUTHOR_COLOR, Frontmatter, MotError, Page, Project, Result, TemplateKind,
    instantiate, parse_start_date, same_folder, split_lines,
};
use crate::frontend::{
    AggregationSource, Dialog, EditMode, FloatingPage, ImportMapForm, ImportSelection, MainView,
    MapSession, NationTab, OpenPage, Session, UiAction, pick_folder, show_launch, show_project,
};

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Application {
    state: WindowState,
    project_dir: PathBuf,
    open_page_id: Option<Uuid>,
    open_map_slug: Option<String>,
    pub(crate) main_view: MainView,
    #[serde(default)]
    pub(crate) show_blame: bool,
    /// Floating color-to-author key.
    #[serde(default)]
    pub(crate) show_blame_key: bool,
    /// Imported project folders, remembered per base project. Paths stay out of `project.json`.
    #[serde(default)]
    aggregations: Vec<ProjectAggregation>,
    #[serde(skip)]
    pub(crate) project: Option<Project>,
    #[serde(skip)]
    pub(crate) session: Session,
}

/// Machine-local list of projects opened in aggregation mode.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct ProjectAggregation {
    project_dir: PathBuf,
    active: bool,
    sources: Vec<PathBuf>,
}

#[derive(Debug, Default, PartialEq, Clone, Copy, Eq, serde::Deserialize, serde::Serialize)]
pub enum WindowState {
    #[default]
    Landing,
    Project,
}

impl Default for Application {
    fn default() -> Self {
        Self {
            state: WindowState::Landing,
            project_dir: PathBuf::new(),
            open_page_id: None,
            open_map_slug: None,
            main_view: MainView::Page,
            show_blame: false,
            show_blame_key: false,
            aggregations: Vec::new(),
            project: None,
            session: Session::default(),
        }
    }
}

impl eframe::App for Application {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, self);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if ui.input(|input| input.modifiers.command && input.key_pressed(egui::Key::S)) {
            self.apply(UiAction::Save);
        }
        let mut actions = Vec::new();
        egui::Panel::top("top_panel").show(ui, |ui| {
            actions.extend(self.menu(ui));
        });
        actions.extend(self.body(ui));
        for action in actions {
            self.apply(action);
        }
    }
}

impl Application {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        set_style(&cc.egui_ctx);
        let mut app: Self = cc
            .storage
            .and_then(|storage| eframe::get_value(storage, eframe::APP_KEY))
            .unwrap_or_default();
        app.restore();
        app
    }

    fn restore(&mut self) {
        if self.state != WindowState::Project || self.project_dir.as_os_str().is_empty() {
            self.state = WindowState::Landing;
            return;
        }
        let saved_id = self.open_page_id;
        let saved_view = self.main_view;
        match Project::open(&self.project_dir) {
            Ok(project) => {
                self.project = Some(project);
                self.state = WindowState::Project;
                if let Some(id) = saved_id.filter(|id| self.project_contains(*id)) {
                    if let Err(err) = self.open_page(id) {
                        self.session.status = err.to_string();
                    }
                    self.main_view = saved_view;
                }
                self.restore_map(saved_view);
                if self.aggregation_active() {
                    self.load_aggregation_sources();
                }
            }
            Err(err) => {
                self.state = WindowState::Landing;
                self.session.status = err.to_string();
            }
        }
    }

    /// Reopen the map that was showing when the app last closed.
    fn restore_map(&mut self, saved_view: MainView) {
        if saved_view == MainView::Map {
            if let Some(slug) = self.open_map_slug.clone() {
                match self.show_map(&slug) {
                    Ok(()) => return,
                    Err(err) => self.session.status = err.to_string(),
                }
            }
        }
        if self.main_view == MainView::Map {
            self.main_view = MainView::Page;
        }
    }

    fn menu(&mut self, ui: &mut egui::Ui) -> Vec<UiAction> {
        let mut actions = Vec::new();
        let in_project = self.state == WindowState::Project && self.project.is_some();
        let name = self
            .project
            .as_ref()
            .map(|project| project.meta.name.clone());
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New").clicked() {
                    actions.push(UiAction::CloseProject);
                }
                if ui.button("Open").clicked() {
                    if let Some(folder) = pick_folder() {
                        actions.push(UiAction::OpenProject(folder));
                    }
                }
                if ui
                    .add_enabled(in_project, egui::Button::new("Save"))
                    .clicked()
                {
                    actions.push(UiAction::Save);
                }
                let mut aggregate = self.aggregation_active();
                let aggregate_response = ui.add_enabled_ui(in_project, |ui| {
                    ui.checkbox(&mut aggregate, "Aggregate projects")
                });
                if aggregate_response.inner.changed() {
                    actions.push(UiAction::ToggleAggregation);
                }
                if ui
                    .add_enabled(in_project, egui::Button::new("Close project"))
                    .clicked()
                {
                    actions.push(UiAction::CloseProject);
                }
                if !cfg!(target_arch = "wasm32") && ui.button("Quit").clicked() {
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("View", |ui| {
                ui.add_enabled_ui(in_project, |ui| {
                    let mut mode = self.session.mode;
                    for (value, label) in [
                        (EditMode::Live, "Edit"),
                        (EditMode::Edit, "Raw"),
                        (EditMode::Split, "Split"),
                        (EditMode::Preview, "Preview"),
                    ] {
                        if ui.selectable_value(&mut mode, value, label).changed() {
                            self.session.mode = mode;
                            for page in &mut self.session.floating {
                                page.mode = mode;
                            }
                        }
                    }
                });
                ui.separator();
                let mut show_blame = self.show_blame;
                if ui.checkbox(&mut show_blame, "Blame highlighting").changed() {
                    actions.push(UiAction::SetBlameHighlight(show_blame));
                }
                let mut show_key = self.show_blame_key;
                if ui
                    .add_enabled_ui(in_project, |ui| ui.checkbox(&mut show_key, "Blame key"))
                    .inner
                    .changed()
                {
                    actions.push(UiAction::SetBlameKey(show_key));
                }
            });
            if let Some(name) = name {
                ui.separator();
                ui.label(egui::RichText::new(name).strong());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::widgets::global_theme_preference_buttons(ui);
            });
        });
        actions
    }

    fn body(&mut self, ui: &mut egui::Ui) -> Vec<UiAction> {
        match self.state {
            WindowState::Landing => {
                let last =
                    (!self.project_dir.as_os_str().is_empty()).then(|| self.project_dir.clone());
                let mut actions = vec![show_launch(ui, &mut self.session, last.as_deref())];
                actions.push(crate::frontend::show_dialogs(ui, &mut self.session.dialog));
                actions
            }
            WindowState::Project => show_project(ui, self),
        }
    }

    fn apply(&mut self, action: UiAction) {
        if matches!(action, UiAction::None) {
            return;
        }
        if let Err(err) = self.dispatch(action) {
            self.session.status = err.to_string();
        }
    }

    fn dispatch(&mut self, action: UiAction) -> Result<()> {
        match action {
            UiAction::None => Ok(()),
            UiAction::OpenDialog(dialog) => {
                self.session.dialog = dialog;
                Ok(())
            }
            UiAction::Save => self.save_with_status(),
            UiAction::ShowTimeline => self.show_timeline(),
            UiAction::ShowMap(slug) => self.show_map(&slug),
            UiAction::OpenPage(id) => self.open_page(id),
            UiAction::OpenFloating(id) => self.open_floating(id),
            UiAction::CloseFloating(id) => self.close_floating(id),
            UiAction::OpenFolder(path) => self.open_folder(&path),
            UiAction::CloseProject => self.close_project(),
            UiAction::OpenProject(path) => self.open_project(path),
            UiAction::CreateProject {
                folder,
                name,
                date,
                author_name,
                author_color,
            } => self.create_project(folder, name, date, author_name, author_color),
            UiAction::ToggleAggregation => self.toggle_aggregation(),
            UiAction::SetBlameHighlight(show) => {
                self.show_blame = show;
                Ok(())
            }
            UiAction::SetBlameKey(show) => {
                self.show_blame_key = show;
                Ok(())
            }
            UiAction::SubmitAuthor { name, color } => self.submit_author(name, color),
            UiAction::AddAggregationSource(path) => self.add_aggregation_source(path),
            UiAction::RemoveAggregationSource(path) => self.remove_aggregation_source(path),
            UiAction::PreviewExternal {
                source_root,
                page_id,
            } => self.preview_external(source_root, page_id),
            UiAction::ImportExternalPage {
                source_root,
                page_id,
            } => self.import_external_page(source_root, page_id),
            UiAction::AppendImportedLines {
                source_root,
                page_id,
                lines,
            } => self.append_imported(source_root, page_id, lines),
            UiAction::SubmitCreatePage {
                parent,
                template,
                title,
                linked_nation,
            } => self.create_from_template(parent, template, title, linked_nation),
            UiAction::SubmitCreateFolder { parent, name } => self.create_folder(parent, name),
            UiAction::SubmitRenamePage { id, title } => self.rename_page(id, title),
            UiAction::SubmitRenameFolder { dir, name } => self.rename_folder(dir, name),
            UiAction::MovePage { id, dest } => self.move_page(id, dest),
            UiAction::SubmitDeletePage(id) => self.delete_page(id),
            UiAction::SubmitDeleteFolder(path) => self.delete_folder(path),
            UiAction::SubmitImportMap(form) => self.import_map(&form),
            UiAction::SubmitDeleteMap(slug) => self.delete_map(&slug),
        }
    }

    fn save_with_status(&mut self) -> Result<()> {
        self.save_open()?;
        self.save_all_floating()?;
        self.save_map()?;
        self.session.status = "Saved.".to_owned();
        Ok(())
    }

    fn show_timeline(&mut self) -> Result<()> {
        self.save_open()?;
        self.save_map()?;
        self.main_view = MainView::Timeline;
        Ok(())
    }

    /// Write the open map's calibration and claims if they changed.
    fn save_map(&mut self) -> Result<()> {
        let (Some(project), Some(map)) = (self.project.as_mut(), self.session.map.as_mut()) else {
            return Ok(());
        };
        if !map.dirty {
            return Ok(());
        }
        project.save_map(&map.slug, &map.meta, map.editor.layer())?;
        map.dirty = false;
        Ok(())
    }

    fn show_map(&mut self, slug: &str) -> Result<()> {
        self.save_open()?;
        self.save_map()?;
        if self.session.map.as_ref().is_none_or(|map| map.slug != slug) {
            let project = self
                .project
                .as_ref()
                .ok_or_else(|| MotError::new("no project is open"))?;
            let doc = project.load_map(slug)?;
            let image = project.map_dir(slug)?.join(&doc.meta.image);
            self.session.map = Some(MapSession::open(doc, &image)?);
        }
        self.open_map_slug = Some(slug.to_owned());
        self.main_view = MainView::Map;
        Ok(())
    }

    fn import_map(&mut self, form: &ImportMapForm) -> Result<()> {
        let image = form
            .image
            .as_ref()
            .ok_or_else(|| MotError::new("choose an image first"))?;
        let number = |text: &str, what: &str| {
            text.trim()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .ok_or_else(|| MotError::new(format!("{what} must be a number")))
        };
        let scale = number(&form.scale, "Pixels per block")?;
        let origin = [number(&form.origin_x, "X")?, number(&form.origin_z, "Z")?];
        let slug = self.require_project()?.create_map(
            &form.name,
            image,
            scale,
            origin,
            &form.dimension,
        )?;
        self.show_map(&slug)?;
        self.session.status = "Imported map.".to_owned();
        Ok(())
    }

    fn delete_map(&mut self, slug: &str) -> Result<()> {
        if self
            .session
            .map
            .as_ref()
            .is_some_and(|map| map.slug == slug)
        {
            self.session.map = None;
            self.open_map_slug = None;
            if self.main_view == MainView::Map {
                self.main_view = MainView::Page;
            }
        }
        self.require_project()?.delete_map(slug)?;
        self.session.status = "Deleted map.".to_owned();
        Ok(())
    }

    fn project_contains(&self, id: Uuid) -> bool {
        self.project
            .as_ref()
            .is_some_and(|project| project.contains(id))
    }

    fn require_project(&mut self) -> Result<&mut Project> {
        self.project
            .as_mut()
            .ok_or_else(|| MotError::new("no project is open"))
    }
}

fn set_style(ctx: &Context) {
    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(30.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(18.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(14.0, FontFamily::Monospace)),
        (TextStyle::Small, FontId::new(14.0, FontFamily::Monospace)),
        (
            TextStyle::Monospace,
            FontId::new(14.0, FontFamily::Monospace),
        ),
    ]
    .into();
    ctx.set_global_style(style);
}

impl Application {
    fn save_open(&mut self) -> Result<()> {
        let Some(open) = self.session.open.as_ref() else {
            return Ok(());
        };
        if !open.is_dirty() {
            return Ok(());
        }
        let id = open.id;
        let frontmatter = open.frontmatter.clone();
        let body = open.body.clone();
        let saved = self.require_project()?.save_page(id, frontmatter, &body)?;
        if let Some(open) = self.session.open.as_mut() {
            open.mark_saved(saved.frontmatter, saved.body, saved.path, saved.blame);
        }
        Ok(())
    }

    fn save_all_floating(&mut self) -> Result<()> {
        let ids: Vec<Uuid> = self
            .session
            .floating
            .iter()
            .map(|page| page.open.id)
            .collect();
        for id in ids {
            self.save_floating(id)?;
        }
        Ok(())
    }

    fn save_floating(&mut self, id: Uuid) -> Result<()> {
        let Some(page) = self
            .session
            .floating
            .iter()
            .find(|page| page.open.id == id && page.open.is_dirty())
        else {
            return Ok(());
        };
        let frontmatter = page.open.frontmatter.clone();
        let body = page.open.body.clone();
        let saved = self.require_project()?.save_page(id, frontmatter, &body)?;
        if let Some(page) = self
            .session
            .floating
            .iter_mut()
            .find(|page| page.open.id == id)
        {
            page.open
                .mark_saved(saved.frontmatter, saved.body, saved.path, saved.blame);
        }
        Ok(())
    }

    fn open_page(&mut self, id: Uuid) -> Result<()> {
        self.save_open()?;
        self.save_map()?;
        let page = self.load_existing(id)?;
        self.install_page(page);
        Ok(())
    }

    fn open_floating(&mut self, id: Uuid) -> Result<()> {
        if let Some(existing) = self
            .session
            .floating
            .iter_mut()
            .find(|page| page.open.id == id)
        {
            existing.visible = true;
            return Ok(());
        }
        let page = self.load_existing(id)?;
        let mut floating = FloatingPage::from_page(page);
        floating.mode = self.session.mode;
        floating.open = self.open_from_open(floating.open);
        self.session.floating.push(floating);
        Ok(())
    }

    fn close_floating(&mut self, id: Uuid) -> Result<()> {
        if let Some(index) = self
            .session
            .floating
            .iter()
            .position(|page| page.open.id == id)
        {
            let page = &self.session.floating[index];
            if page.open.is_dirty() {
                let frontmatter = page.open.frontmatter.clone();
                let body = page.open.body.clone();
                self.require_project()?.save_page(id, frontmatter, &body)?;
            }
            self.session.floating.remove(index);
        }
        Ok(())
    }

    fn load_existing(&self, id: Uuid) -> Result<Page> {
        self.project
            .as_ref()
            .ok_or_else(|| MotError::new("no project is open"))?
            .load_page(id)
    }

    fn install_page(&mut self, page: Page) {
        let open = self.open_from(page);
        self.open_page_id = Some(open.id);
        self.main_view = MainView::Page;
        self.session.nation_tab = NationTab::Notes;
        self.session.open = Some(open);
    }

    fn open_from(&self, page: Page) -> OpenPage {
        let blame = self
            .project
            .as_ref()
            .map(|project| project.blame.spans(page.frontmatter.id).to_vec())
            .unwrap_or_default();
        OpenPage::from_page(page).with_blame(blame)
    }

    /// Attach the project's blame to a page that was built before the spans were known.
    fn open_from_open(&self, mut open: OpenPage) -> OpenPage {
        open.blame = self
            .project
            .as_ref()
            .map(|project| project.blame.spans(open.id).to_vec())
            .unwrap_or_default();
        open
    }

    fn open_folder(&mut self, relative: &Path) -> Result<()> {
        self.save_open()?;
        let index = self
            .project
            .as_ref()
            .ok_or_else(|| MotError::new("no project is open"))?
            .root
            .join(relative)
            .join("index.md");
        if let Some(id) = self.page_id_at(&index) {
            return self.open_page(id);
        }
        let title = relative
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Folder")
            .to_owned();
        let parent = index
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| relative.to_path_buf());
        let id = self
            .require_project()?
            .create_page(&parent, Frontmatter::note(title), "")?;
        self.open_page(id)
    }

    fn page_id_at(&self, path: &Path) -> Option<Uuid> {
        self.project.as_ref().and_then(|project| {
            project
                .pages()
                .iter()
                .find(|page| page.path == path)
                .map(|page| page.frontmatter.id)
        })
    }

    fn close_project(&mut self) -> Result<()> {
        self.save_open()?;
        self.save_all_floating()?;
        self.save_map()?;
        self.project = None;
        self.session.open = None;
        self.session.map = None;
        self.open_map_slug = None;
        self.session.floating.clear();
        self.session.sources.clear();
        self.session.imports.clear();
        self.session.dialog = Dialog::None;
        self.state = WindowState::Landing;
        self.open_page_id = None;
        self.main_view = MainView::Page;
        Ok(())
    }

    fn open_project(&mut self, path: PathBuf) -> Result<()> {
        self.save_open()?;
        self.save_map()?;
        let project = Project::open(&path)?;
        self.session.status = format!("Opened {}.", project.meta.name);
        self.set_project(project)
    }

    fn create_project(
        &mut self,
        folder: PathBuf,
        name: String,
        date: String,
        author_name: String,
        author_color: [u8; 3],
    ) -> Result<()> {
        self.save_open()?;
        self.save_map()?;
        let start = parse_start_date(&date)?;
        let author = Author::new(author_name, author_color)?;
        let project = Project::create(&folder, &name, start, author)?;
        self.session.status = "Project created.".to_owned();
        self.set_project(project)
    }

    fn set_project(&mut self, project: Project) -> Result<()> {
        self.project_dir = project.root.clone();
        let root_id = project
            .pages()
            .iter()
            .find(|page| page.path == project.root.join("index.md"))
            .map(|page| page.frontmatter.id);
        self.project = Some(project);
        self.state = WindowState::Project;
        self.session.open = None;
        self.session.map = None;
        self.open_map_slug = None;
        self.session.floating.clear();
        self.session.sources.clear();
        self.session.imports.clear();
        self.session.dialog = Dialog::None;
        self.main_view = MainView::Page;
        self.open_page_id = None;
        if let Some(id) = root_id {
            self.open_page(id)?;
        }
        if self.aggregation_active() {
            self.load_aggregation_sources();
        }
        Ok(())
    }

    pub(crate) fn aggregation_active(&self) -> bool {
        self.state == WindowState::Project
            && self
                .aggregations
                .iter()
                .any(|item| item.active && same_folder(&item.project_dir, &self.project_dir))
    }

    fn create_from_template(
        &mut self,
        parent: PathBuf,
        template: TemplateKind,
        title: String,
        linked_nation: Option<String>,
    ) -> Result<()> {
        self.save_open()?;
        let (mut frontmatter, body) = instantiate(template, title);
        if let Some(nation) = linked_nation {
            if let Some(meta) = frontmatter.event_mut() {
                meta.nations.push(nation);
            }
        }
        let directory = if let Some(section) = template.section() {
            self.require_project()?.ensure_section(section)?
        } else {
            self.project
                .as_ref()
                .ok_or_else(|| MotError::new("no project is open"))?
                .root
                .join(parent)
        };
        let id = self
            .require_project()?
            .create_page(&directory, frontmatter, &body)?;
        self.open_page(id)?;
        self.session.status = "Created page.".to_owned();
        Ok(())
    }

    fn create_folder(&mut self, parent: PathBuf, name: String) -> Result<()> {
        self.save_open()?;
        let id = self.require_project()?.create_folder(&parent, &name)?;
        self.open_page(id)?;
        self.session.status = "Created folder.".to_owned();
        Ok(())
    }

    /// Rename a page. The title is the page's name everywhere: the file on
    /// disk, the tree, and (for a folder's index page) the folder itself.
    fn rename_page(&mut self, id: Uuid, title: String) -> Result<()> {
        let title = title.trim().to_owned();
        let old_title = self
            .project
            .as_ref()
            .and_then(|project| project.summary(id))
            .map(|summary| summary.frontmatter.title.clone());
        let result = self.apply_rename(id, &title);
        if result.is_err() {
            // A rejected title (empty, or used by another page) goes back to
            // what is on disk, so it cannot block later saves.
            self.revert_unsaved_title(id);
            return result;
        }
        if old_title.as_deref() != Some(title.as_str()) {
            self.reload_clean_pages();
            self.sync_folder_name(id, &title)?;
        }
        self.session.status = "Renamed.".to_owned();
        Ok(())
    }

    fn apply_rename(&mut self, id: Uuid, title: &str) -> Result<()> {
        if self.session.open.as_ref().is_some_and(|page| page.id == id) {
            if let Some(open) = self.session.open.as_mut() {
                open.frontmatter.title = title.to_owned();
            }
            return self.save_open();
        }
        if let Some(page) = self
            .session
            .floating
            .iter_mut()
            .find(|page| page.open.id == id)
        {
            page.open.frontmatter.title = title.to_owned();
            return self.save_floating(id);
        }
        self.save_open()?;
        let page = self.load_existing(id)?;
        let mut frontmatter = page.frontmatter;
        frontmatter.title = title.to_owned();
        let body = page.body.contents();
        self.require_project()?.save_page(id, frontmatter, &body)?;
        Ok(())
    }

    fn revert_unsaved_title(&mut self, id: Uuid) {
        let open = self
            .session
            .open
            .iter_mut()
            .chain(self.session.floating.iter_mut().map(|page| &mut page.open));
        for page in open.filter(|page| page.id == id) {
            page.frontmatter.title = page.saved_frontmatter.title.clone();
        }
    }

    /// Pages open without edits are re-read, so a rename that rewrote links in
    /// other pages is not undone by a stale copy being saved later.
    fn reload_clean_pages(&mut self) {
        let clean: Vec<Uuid> = self
            .session
            .open
            .iter()
            .chain(self.session.floating.iter().map(|page| &page.open))
            .filter(|page| !page.is_dirty())
            .map(|page| page.id)
            .collect();
        for id in clean {
            let Ok(page) = self.load_existing(id) else {
                continue;
            };
            let fresh = self.open_from(page);
            if let Some(open) = self.session.open.as_mut().filter(|open| open.id == id) {
                *open = fresh.clone();
            }
            if let Some(floating) = self
                .session
                .floating
                .iter_mut()
                .find(|page| page.open.id == id)
            {
                floating.open = fresh;
            }
        }
    }

    /// A folder's index page is shown in the tree as the folder, so renaming
    /// the page renames the folder to match. The project root keeps its name.
    fn sync_folder_name(&mut self, id: Uuid, title: &str) -> Result<()> {
        let Some(project) = self.project.as_ref() else {
            return Ok(());
        };
        let Some(summary) = project.summary(id) else {
            return Ok(());
        };
        let Some(dir) = summary.path.parent().filter(|_| {
            summary
                .path
                .file_name()
                .is_some_and(|name| name == "index.md")
        }) else {
            return Ok(());
        };
        if dir == project.root || dir.file_name().is_some_and(|name| name == title) {
            return Ok(());
        }
        let relative = project.relative(dir);
        self.rename_folder(relative, title.to_owned())
            .map_err(|err| MotError::new(format!("Page renamed, but its folder was not: {err}")))
    }

    fn rename_folder(&mut self, dir: PathBuf, name: String) -> Result<()> {
        self.save_open()?;
        let open_id = self.session.open.as_ref().map(|page| page.id);
        self.require_project()?.rename_folder(&dir, &name)?;
        if let Some(id) = open_id.filter(|id| self.project_contains(*id)) {
            let page = self.load_existing(id)?;
            self.install_page(page);
        }
        self.session.status = "Renamed folder.".to_owned();
        Ok(())
    }

    fn move_page(&mut self, id: Uuid, dest: PathBuf) -> Result<()> {
        self.save_open()?;
        self.require_project()?.move_page(id, &dest)?;
        self.refresh_page_path(id);
        self.session.status = "Moved.".to_owned();
        Ok(())
    }

    /// Keep open / floating editors pointed at the file after it moved on disk.
    fn refresh_page_path(&mut self, id: Uuid) {
        let Some(path) = self
            .project
            .as_ref()
            .and_then(|project| project.summary(id))
            .map(|summary| summary.path.clone())
        else {
            return;
        };
        if let Some(open) = self.session.open.as_mut().filter(|page| page.id == id) {
            open.path = path.clone();
        }
        for page in self
            .session
            .floating
            .iter_mut()
            .filter(|page| page.open.id == id)
        {
            page.open.path = path.clone();
        }
    }

    fn delete_page(&mut self, id: Uuid) -> Result<()> {
        if self.session.open.as_ref().is_some_and(|page| page.id == id) {
            self.session.open = None;
            self.open_page_id = None;
        }
        self.session.floating.retain(|page| page.open.id != id);
        self.require_project()?.delete_page(id)?;
        self.session.status = "Deleted.".to_owned();
        Ok(())
    }

    fn delete_folder(&mut self, relative: PathBuf) -> Result<()> {
        let absolute = self
            .project
            .as_ref()
            .ok_or_else(|| MotError::new("no project is open"))?
            .root
            .join(&relative);
        if self
            .session
            .open
            .as_ref()
            .is_some_and(|page| page.path.starts_with(&absolute))
        {
            self.session.open = None;
            self.open_page_id = None;
        }
        self.session
            .floating
            .retain(|page| !page.open.path.starts_with(&absolute));
        self.require_project()?.delete_folder(&relative)?;
        self.session.status = "Deleted folder.".to_owned();
        Ok(())
    }

    fn toggle_aggregation(&mut self) -> Result<()> {
        if self.aggregation_active() {
            self.set_aggregation_active(false);
            self.session.sources.clear();
            self.session.imports.clear();
            return Ok(());
        }
        if self
            .project
            .as_ref()
            .is_some_and(|project| project.meta.author.is_none())
        {
            self.session.dialog = Dialog::SetAuthor {
                name: String::new(),
                color: DEFAULT_AUTHOR_COLOR,
            };
            return Ok(());
        }
        self.set_aggregation_active(true);
        self.load_aggregation_sources();
        Ok(())
    }

    fn submit_author(&mut self, name: String, color: [u8; 3]) -> Result<()> {
        let author = Author::new(name, color)?;
        self.require_project()?.set_author(author)?;
        self.set_aggregation_active(true);
        self.load_aggregation_sources();
        self.session.status = "Author saved.".to_owned();
        Ok(())
    }

    fn set_aggregation_active(&mut self, active: bool) {
        let dir = self.project_dir.clone();
        if let Some(entry) = self
            .aggregations
            .iter_mut()
            .find(|item| same_folder(&item.project_dir, &dir))
        {
            entry.active = active;
            return;
        }
        self.aggregations.push(ProjectAggregation {
            project_dir: dir,
            active,
            sources: Vec::new(),
        });
    }

    fn aggregation_entry(&mut self) -> &mut ProjectAggregation {
        let dir = self.project_dir.clone();
        if let Some(index) = self
            .aggregations
            .iter()
            .position(|item| same_folder(&item.project_dir, &dir))
        {
            return &mut self.aggregations[index];
        }
        self.aggregations.push(ProjectAggregation {
            project_dir: dir,
            active: false,
            sources: Vec::new(),
        });
        self.aggregations
            .last_mut()
            .expect("entry was just inserted")
    }

    fn load_aggregation_sources(&mut self) {
        let paths = self
            .aggregations
            .iter()
            .find(|item| same_folder(&item.project_dir, &self.project_dir))
            .map(|item| item.sources.clone())
            .unwrap_or_default();
        self.session.sources.clear();
        let mut errors = Vec::new();
        for path in paths {
            match Project::open(&path) {
                Ok(project) => self.session.sources.push(AggregationSource {
                    path,
                    project: Some(project),
                    error: None,
                }),
                Err(err) => {
                    let message = err.to_string();
                    errors.push(format!("{} ({message})", path.display()));
                    self.session.sources.push(AggregationSource {
                        path,
                        project: None,
                        error: Some(message),
                    });
                }
            }
        }
        if !errors.is_empty() {
            self.session.status = format!("Could not open {}", errors.join("; "));
        }
    }

    fn add_aggregation_source(&mut self, path: PathBuf) -> Result<()> {
        let base = self
            .project
            .as_ref()
            .ok_or_else(|| MotError::new("no project is open"))?;
        if same_folder(&base.root, &path) {
            return Err(MotError::new("that folder is the open project"));
        }
        if self
            .session
            .sources
            .iter()
            .any(|source| same_folder(&source.path, &path))
        {
            return Err(MotError::new("that project is already added"));
        }
        let project = Project::open(&path)?;
        let name = project.meta.name.clone();
        self.session.sources.push(AggregationSource {
            path: path.clone(),
            project: Some(project),
            error: None,
        });
        let entry = self.aggregation_entry();
        entry.active = true;
        entry.sources.push(path);
        self.session.status = format!("Added {name}.");
        Ok(())
    }

    fn remove_aggregation_source(&mut self, path: PathBuf) -> Result<()> {
        self.session
            .sources
            .retain(|source| !same_folder(&source.path, &path));
        self.session
            .imports
            .retain(|selection| !same_folder(&selection.source_root, &path));
        let entry = self.aggregation_entry();
        entry.sources.retain(|source| !same_folder(source, &path));
        Ok(())
    }

    fn imported_project(&self, root: &Path) -> Result<Project> {
        self.session
            .sources
            .iter()
            .find(|source| same_folder(&source.path, root))
            .and_then(|source| source.project.clone())
            .ok_or_else(|| MotError::new("imported project is not open"))
    }

    fn preview_external(&mut self, source_root: PathBuf, page_id: uuid::Uuid) -> Result<()> {
        let source = self.imported_project(&source_root)?;
        let summary = source
            .summary(page_id)
            .ok_or_else(|| MotError::new("page is not in the imported project"))?;
        let relative = source.relative(&summary.path);
        let page = Page::load(&summary.path)?;
        let lines = split_lines(&page.body.contents());
        let count = lines.len();
        let base_id = self.project.as_ref().and_then(|project| {
            project
                .page_by_relative(&relative)
                .map(|page| page.frontmatter.id)
        });
        if let Some(index) = self.session.imports.iter().position(|selection| {
            selection.page_id == page_id && same_folder(&selection.source_root, &source_root)
        }) {
            let existing = self.session.imports.remove(index);
            self.session.imports.push(existing);
        } else {
            self.session.imports.push(ImportSelection {
                source_root,
                page_id,
                relative,
                lines,
                checked: vec![false; count],
            });
        }
        // Keep the main pane on the matching base page so the float can sit beside it.
        if let Some(id) = base_id {
            let showing = self.main_view == MainView::Page
                && self.session.open.as_ref().is_some_and(|page| page.id == id);
            if !showing {
                self.open_page(id)?;
            }
        }
        Ok(())
    }

    fn import_external_page(&mut self, source_root: PathBuf, page_id: uuid::Uuid) -> Result<()> {
        self.save_open()?;
        self.save_all_floating()?;
        let source = self.imported_project(&source_root)?;
        let id = self.require_project()?.import_page(&source, page_id)?;
        self.close_import(&source_root, page_id);
        self.open_page(id)?;
        self.session.status = "Added page.".to_owned();
        Ok(())
    }

    fn append_imported(
        &mut self,
        source_root: PathBuf,
        page_id: uuid::Uuid,
        lines: Vec<usize>,
    ) -> Result<()> {
        self.save_open()?;
        self.save_all_floating()?;
        let source = self.imported_project(&source_root)?;
        let id = self
            .require_project()?
            .append_imported_lines(&source, page_id, &lines)?;
        let showing = self.main_view == MainView::Page
            && self.session.open.as_ref().is_some_and(|page| page.id == id);
        if showing {
            self.reload_buffers(id)?;
        } else {
            self.open_page(id)?;
        }
        if let Some(selection) = self.session.imports.iter_mut().find(|selection| {
            selection.page_id == page_id && same_folder(&selection.source_root, &source_root)
        }) {
            selection.checked.fill(false);
        }
        self.session.status = format!("Appended {} lines.", lines.len());
        Ok(())
    }

    fn close_import(&mut self, source_root: &std::path::Path, page_id: uuid::Uuid) {
        self.session.imports.retain(|selection| {
            !(selection.page_id == page_id && same_folder(&selection.source_root, source_root))
        });
    }

    fn reload_buffers(&mut self, id: uuid::Uuid) -> Result<()> {
        let page = self.load_existing(id)?;
        let fresh = self.open_from(page);
        if let Some(open) = self.session.open.as_mut().filter(|open| open.id == id) {
            *open = fresh.clone();
        }
        if let Some(floating) = self
            .session
            .floating
            .iter_mut()
            .find(|page| page.open.id == id)
        {
            floating.open = fresh;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Application;
    use crate::backend::TemplateKind;
    use crate::frontend::UiAction;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn new_page(app: &mut Application, title: &str) -> Uuid {
        app.dispatch(UiAction::SubmitCreatePage {
            parent: PathBuf::new(),
            template: TemplateKind::Note,
            title: title.to_owned(),
            linked_nation: None,
        })
        .expect("create page");
        app.session.open.as_ref().expect("open page").id
    }

    fn rename_open(app: &mut Application, title: &str) -> crate::backend::Result<()> {
        let open = app.session.open.as_mut().expect("open page");
        open.frontmatter.title = title.to_owned();
        let id = open.id;
        app.dispatch(UiAction::SubmitRenamePage {
            id,
            title: title.to_owned(),
        })
    }

    #[test]
    fn renaming_the_open_page_renames_its_file() {
        let dir = std::env::temp_dir().join(format!("mot-app-{}", Uuid::new_v4()));
        let mut app = Application::default();
        app.dispatch(UiAction::CreateProject {
            folder: dir.clone(),
            name: "Campaign".to_owned(),
            date: String::new(),
            author_name: "Tester".to_owned(),
            author_color: [120, 120, 120],
        })
        .expect("project");

        let rome = new_page(&mut app, "Rome");
        assert!(dir.join("rome.md").is_file());
        let other = new_page(&mut app, "Gaul");
        app.session.open.as_mut().unwrap().body = "See [[Rome]].".to_owned();
        app.dispatch(UiAction::OpenPage(rome)).expect("switch");

        rename_open(&mut app, "  Roman Empire ").expect("rename");
        assert!(dir.join("roman-empire.md").is_file());
        assert!(!dir.join("rome.md").exists());
        let open = app.session.open.as_ref().unwrap();
        assert_eq!(open.frontmatter.title, "Roman Empire");
        assert_eq!(open.path, dir.join("roman-empire.md"));
        // Links in other pages follow the new name.
        let linked = app.project.as_ref().unwrap().load_page(other).unwrap();
        assert_eq!(linked.body.contents(), "See [[Roman Empire]].");

        // A title another page already uses is refused and the field reverts.
        app.dispatch(UiAction::OpenPage(other)).expect("switch");
        assert!(rename_open(&mut app, "Roman Empire").is_err());
        assert_eq!(app.session.open.as_ref().unwrap().frontmatter.title, "Gaul");
        assert!(dir.join("gaul.md").is_file());
        assert!(rename_open(&mut app, "   ").is_err());
        assert_eq!(app.session.open.as_ref().unwrap().frontmatter.title, "Gaul");
    }

    #[test]
    fn renaming_a_folder_page_renames_the_folder() {
        let dir = std::env::temp_dir().join(format!("mot-app-{}", Uuid::new_v4()));
        let mut app = Application::default();
        app.dispatch(UiAction::CreateProject {
            folder: dir.clone(),
            name: "Campaign".to_owned(),
            date: String::new(),
            author_name: "Tester".to_owned(),
            author_color: [120, 120, 120],
        })
        .expect("project");
        app.dispatch(UiAction::SubmitCreateFolder {
            parent: PathBuf::new(),
            name: "Provinces".to_owned(),
        })
        .expect("folder");
        assert!(dir.join("Provinces").join("index.md").is_file());

        rename_open(&mut app, "Colonies").expect("rename");
        assert!(dir.join("Colonies").join("index.md").is_file());
        assert!(!dir.join("Provinces").exists());
        let open = app.session.open.as_ref().unwrap();
        assert_eq!(open.frontmatter.title, "Colonies");
        assert_eq!(open.path, dir.join("Colonies").join("index.md"));

        // The project's own index page keeps its folder.
        let root = app
            .project
            .as_ref()
            .unwrap()
            .pages()
            .iter()
            .find(|page| page.path == dir.join("index.md"))
            .map(|page| page.frontmatter.id)
            .unwrap();
        app.dispatch(UiAction::OpenPage(root)).expect("root");
        rename_open(&mut app, "Renamed Campaign").expect("rename root");
        assert!(dir.join("index.md").is_file());
    }
}
