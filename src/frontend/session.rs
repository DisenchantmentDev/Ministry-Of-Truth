use std::path::PathBuf;

use egui_commonmark::CommonMarkCache;
use uuid::Uuid;

use crate::backend::{BlameSpan, DEFAULT_AUTHOR_COLOR, Frontmatter, Page, Project};
use crate::frontend::Dialog;
use crate::frontend::live_markdown::LiveMarkdownState;
use crate::frontend::map_state::MapSession;

/// Which markdown surface is in the main pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MainView {
    Page,
    Timeline,
    Map,
}

impl Default for MainView {
    fn default() -> Self {
        Self::Page
    }
}

/// How the page body is shown in the main pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMode {
    Edit,
    Preview,
    Split,
    /// Styled source editing, shown as "Edit" in the View menu.
    Live,
}

impl Default for EditMode {
    fn default() -> Self {
        Self::Live
    }
}

/// Extra nation-page tabs. Notes is the markdown body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NationTab {
    Notes,
    Events,
    Relations,
    Members,
    Map,
}

impl Default for NationTab {
    fn default() -> Self {
        Self::Notes
    }
}

/// The page currently loaded into the editor.
#[derive(Debug, Clone)]
pub struct OpenPage {
    pub id: Uuid,
    pub path: PathBuf,
    pub saved_frontmatter: Frontmatter,
    pub saved_body: String,
    pub frontmatter: Frontmatter,
    pub body: String,
    /// Authors of `saved_body`. The live editor re-attributes unsaved edits from this.
    pub blame: Vec<BlameSpan>,
}

impl OpenPage {
    pub(crate) fn from_page(page: Page) -> Self {
        let body = page.body.contents();
        Self {
            id: page.frontmatter.id,
            path: page.path,
            saved_frontmatter: page.frontmatter.clone(),
            saved_body: body.clone(),
            frontmatter: page.frontmatter,
            body,
            blame: Vec::new(),
        }
    }

    pub(crate) fn with_blame(mut self, blame: Vec<BlameSpan>) -> Self {
        self.blame = blame;
        self
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.frontmatter != self.saved_frontmatter || self.body != self.saved_body
    }

    pub(crate) fn mark_saved(
        &mut self,
        frontmatter: Frontmatter,
        body: String,
        path: PathBuf,
        blame: Vec<BlameSpan>,
    ) {
        self.id = frontmatter.id;
        self.path = path;
        self.saved_frontmatter = frontmatter.clone();
        self.saved_body = body.clone();
        self.frontmatter = frontmatter;
        self.body = body;
        self.blame = blame;
    }
}

/// One other project opened into the aggregation tree.
pub struct AggregationSource {
    pub path: PathBuf,
    pub project: Option<Project>,
    pub error: Option<String>,
}

/// Lines from an imported page, waiting to be copied into the base project.
pub struct ImportSelection {
    pub source_root: PathBuf,
    pub page_id: Uuid,
    pub relative: PathBuf,
    pub lines: Vec<String>,
    pub checked: Vec<bool>,
}

/// A page open in a movable, resizable overlay window.
pub struct FloatingPage {
    pub open: OpenPage,
    pub visible: bool,
    pub mode: EditMode,
    pub nation_tab: NationTab,
    pub cache: CommonMarkCache,
    pub live_markdown: LiveMarkdownState,
}

impl FloatingPage {
    pub(crate) fn from_page(page: Page) -> Self {
        Self {
            open: OpenPage::from_page(page),
            visible: true,
            mode: EditMode::default(),
            nation_tab: NationTab::default(),
            cache: CommonMarkCache::default(),
            live_markdown: LiveMarkdownState::default(),
        }
    }
}

/// Frame-local UI state that is not written into `project.json`.
pub struct Session {
    pub open: Option<OpenPage>,
    pub mode: EditMode,
    pub nation_tab: NationTab,
    pub dialog: Dialog,
    pub status: String,
    pub cache: CommonMarkCache,
    pub live_markdown: LiveMarkdownState,
    pub floating: Vec<FloatingPage>,
    /// The map open in the Map view, if any.
    pub map: Option<MapSession>,
    pub new_name: String,
    pub new_date: String,
    pub new_author: String,
    pub new_author_color: [u8; 3],
    pub sources: Vec<AggregationSource>,
    /// External pages open in floating windows during aggregation.
    pub imports: Vec<ImportSelection>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            open: None,
            mode: EditMode::default(),
            nation_tab: NationTab::Notes,
            dialog: Dialog::None,
            status: String::new(),
            cache: CommonMarkCache::default(),
            live_markdown: LiveMarkdownState::default(),
            floating: Vec::new(),
            map: None,
            new_name: String::new(),
            new_date: String::new(),
            new_author: String::new(),
            new_author_color: DEFAULT_AUTHOR_COLOR,
            sources: Vec::new(),
            imports: Vec::new(),
        }
    }
}
