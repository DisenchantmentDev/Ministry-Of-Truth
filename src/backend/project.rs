use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use uuid::Uuid;

use crate::backend::blame::{Author, BlameFile, append_body, compress, reblame, split_lines};
use crate::backend::buffers::TextBuf;
use crate::backend::error::{MotError, Result};
use crate::backend::links::{resolve_link, rewrite_title_fields, rewrite_wiki_links};
use crate::backend::map::{
    ClaimLayer, MAP_SCHEMA, MapDoc, MapMeta, MapSummary, read_claims, read_meta, write_claims,
    write_meta,
};
use crate::backend::page::{Frontmatter, Page, PageData};

const SCHEMA: u32 = 1;
const MAPS_DIR: &str = "maps";
/// Default folders for nation, player, event, location, and conflict pages.
pub(crate) const NATIONS_DIR: &str = "Nations";
pub(crate) const PLAYERS_DIR: &str = "Players";
pub(crate) const EVENTS_DIR: &str = "Events";
pub(crate) const LOCATIONS_DIR: &str = "Locations";
pub(crate) const CONFLICTS_DIR: &str = "Conflicts";
const MAP_IMAGE_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];

pub(crate) fn parse_start_date(text: &str) -> Result<Option<NaiveDate>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map(Some)
        .map_err(|_| MotError::new("Day 1 must be YYYY-MM-DD"))
}

/// Top-level event metadata stored in `project.json`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectMeta {
    pub schema: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<NaiveDate>,
    /// Who created this project. Absent on projects made before authors existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<Author>,
}

/// Frontmatter and path for one page. The body stays on disk until opened.
#[derive(Debug, Clone)]
pub struct PageSummary {
    pub path: PathBuf,
    pub frontmatter: Frontmatter,
    /// Title, structured fields, and body. The page id is left out, so two
    /// projects can hold the same page under different ids.
    content: u64,
}

/// A page after it has been written, including any title-rewrite edits.
#[derive(Debug, Clone)]
pub struct SavedPage {
    pub path: PathBuf,
    pub frontmatter: Frontmatter,
    pub body: String,
    pub blame: Vec<crate::backend::BlameSpan>,
}

/// A nation page as seen by the map editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NationInfo {
    pub id: Uuid,
    pub title: String,
    pub color: [u8; 3],
}

/// How an imported page compares with the base project at the same relative path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AggregateStatus {
    /// The base project has no page at that path.
    Missing,
    /// Title, structured fields, and body match.
    Same,
    /// The path exists in both, and the page content does not match.
    Different,
}

/// An open project folder.
#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub meta: ProjectMeta,
    pages: Vec<PageSummary>,
    maps: Vec<MapSummary>,
    pub warnings: Vec<String>,
    pub blame: BlameFile,
}

impl Project {
    pub(crate) fn create(
        root: &Path,
        name: &str,
        start_date: Option<NaiveDate>,
        author: Author,
    ) -> Result<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Err(MotError::new("project name cannot be empty"));
        }
        fs::create_dir_all(root)?;
        let project_file = root.join("project.json");
        if project_file.exists() {
            return Err(MotError::new("folder already contains a project"));
        }
        let meta = ProjectMeta {
            schema: SCHEMA,
            name: name.to_owned(),
            start_date,
            author: Some(author),
        };
        fs::write(&project_file, serde_json::to_vec_pretty(&meta)?)?;
        write_scaffold(root, name)?;
        Self::open(root)
    }

    pub(crate) fn open(root: &Path) -> Result<Self> {
        let text = fs::read_to_string(root.join("project.json"))?;
        let meta: ProjectMeta = serde_json::from_str(&text)?;
        if meta.schema != SCHEMA {
            return Err(MotError::new(format!(
                "unsupported project schema {}",
                meta.schema
            )));
        }
        let mut project = Self {
            root: root.to_path_buf(),
            meta,
            pages: Vec::new(),
            maps: Vec::new(),
            warnings: Vec::new(),
            blame: BlameFile::default(),
        };
        project.rescan()?;
        match BlameFile::load(&project.root) {
            Ok(blame) => project.blame = blame,
            Err(err) => project.warnings.push(format!("blame.json: {err}")),
        }
        Ok(project)
    }

    pub(crate) fn set_author(&mut self, author: Author) -> Result<()> {
        self.meta.author = Some(author);
        self.save_meta()
    }

    pub(crate) fn save_meta(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.meta)?;
        fs::write(self.root.join("project.json"), bytes)?;
        Ok(())
    }

    pub(crate) fn rescan(&mut self) -> Result<()> {
        let mut pages = Vec::new();
        let mut warnings = Vec::new();
        walk(&self.root, &mut pages, &mut warnings)?;
        warnings.extend(duplicate_warnings(&pages));
        self.maps = scan_maps(&self.root.join(MAPS_DIR), &mut warnings);
        self.pages = pages;
        self.warnings = warnings;
        Ok(())
    }

    pub(crate) fn pages(&self) -> &[PageSummary] {
        &self.pages
    }

    /// The project root note (`index.md` at the project folder).
    pub(crate) fn root_page(&self) -> Option<&PageSummary> {
        let root = self.root.join("index.md");
        self.pages.iter().find(|page| page.path == root)
    }

    /// Whether `path` is the project root note.
    pub(crate) fn is_root_page(&self, path: &Path) -> bool {
        path == self.root.join("index.md")
    }

    /// Campaign day stored on the root note. Entries after this are planned.
    pub(crate) fn current_day(&self) -> Option<i32> {
        let page = self.root_page()?;
        match &page.frontmatter.data {
            PageData::Note(meta) => meta.current_day,
            _ => None,
        }
    }

    /// Every nation page, sorted by title.
    pub(crate) fn nations(&self) -> Vec<NationInfo> {
        let mut nations: Vec<NationInfo> = self
            .pages
            .iter()
            .filter_map(|page| match &page.frontmatter.data {
                PageData::Nation(meta) => Some(NationInfo {
                    id: page.frontmatter.id,
                    title: page.frontmatter.title.clone(),
                    color: meta.color_for(page.frontmatter.id),
                }),
                _ => None,
            })
            .collect();
        nations.sort_by_key(|nation| nation.title.to_lowercase());
        nations
    }

    pub(crate) fn maps(&self) -> &[MapSummary] {
        &self.maps
    }

    /// Folder holding a map's files.
    pub(crate) fn map_dir(&self, slug: &str) -> Result<PathBuf> {
        if !valid_folder_name(slug) {
            return Err(MotError::new("invalid map name"));
        }
        Ok(self.root.join(MAPS_DIR).join(slug))
    }

    /// Import an image as a new map and return its slug.
    pub(crate) fn create_map(
        &mut self,
        name: &str,
        source: &Path,
        px_per_block: f64,
        origin_block: [f64; 2],
        dimension: &str,
    ) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(MotError::new("map name cannot be empty"));
        }
        let extension = source
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|ext| MAP_IMAGE_EXTENSIONS.contains(&ext.as_str()))
            .ok_or_else(|| MotError::new("the map image must be a PNG or JPEG file"))?;
        let (width, height) = image::image_dimensions(source)?;
        let meta = MapMeta {
            schema: MAP_SCHEMA,
            name: name.to_owned(),
            image: format!("base.{extension}"),
            image_size: [width, height],
            px_per_block,
            origin_block,
            dimension: dimension.trim().to_owned(),
        };
        meta.validate()?;

        let maps_root = self.root.join(MAPS_DIR);
        fs::create_dir_all(&maps_root)?;
        let slug = unique_dir_slug(&maps_root, &slugify(name));
        let dir = maps_root.join(&slug);
        fs::create_dir(&dir)?;
        let written = fs::copy(source, dir.join(&meta.image))
            .map_err(MotError::from)
            .and_then(|_| write_meta(&dir, &meta))
            .and_then(|()| write_claims(&dir, &ClaimLayer::default()));
        if let Err(err) = written {
            let _ = fs::remove_dir_all(&dir);
            return Err(err);
        }
        self.rescan()?;
        Ok(slug)
    }

    pub(crate) fn load_map(&self, slug: &str) -> Result<MapDoc> {
        let dir = self.map_dir(slug)?;
        Ok(MapDoc {
            slug: slug.to_owned(),
            meta: read_meta(&dir)?,
            claims: read_claims(&dir)?,
        })
    }

    pub(crate) fn save_map(
        &mut self,
        slug: &str,
        meta: &MapMeta,
        claims: &ClaimLayer,
    ) -> Result<()> {
        meta.validate()?;
        let dir = self.map_dir(slug)?;
        write_meta(&dir, meta)?;
        write_claims(&dir, claims)?;
        if let Some(summary) = self.maps.iter_mut().find(|map| map.slug == slug) {
            summary.meta = meta.clone();
            summary.counts = claims.counts();
            summary.block_area = claims.block_area();
        }
        Ok(())
    }

    pub(crate) fn delete_map(&mut self, slug: &str) -> Result<()> {
        let dir = self.map_dir(slug)?;
        fs::remove_dir_all(dir)?;
        self.rescan()?;
        Ok(())
    }

    pub(crate) fn contains(&self, id: Uuid) -> bool {
        self.summary(id).is_some()
    }

    pub(crate) fn summary(&self, id: Uuid) -> Option<&PageSummary> {
        self.pages.iter().find(|page| page.frontmatter.id == id)
    }

    pub(crate) fn resolve_title(&self, link: &str) -> Option<Uuid> {
        resolve_link(
            self.pages.iter().map(|page| {
                let stem = page.path.file_stem().and_then(|stem| stem.to_str());
                (page.frontmatter.title.as_str(), stem, page.frontmatter.id)
            }),
            link,
        )
    }

    pub(crate) fn title_taken(&self, title: &str, except: Option<Uuid>) -> bool {
        self.pages.iter().any(|page| {
            except != Some(page.frontmatter.id)
                && page.frontmatter.title.eq_ignore_ascii_case(title)
        })
    }

    pub(crate) fn relative(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.root).unwrap_or(path).to_path_buf()
    }

    pub(crate) fn load_page(&self, id: Uuid) -> Result<Page> {
        let path = self
            .summary(id)
            .ok_or_else(|| MotError::new("page is not in the project"))?
            .path
            .clone();
        Page::load(&path)
    }

    pub(crate) fn events_for_nation(&self, nation: &str) -> Vec<&PageSummary> {
        self.pages
            .iter()
            .filter(|page| event_mentions_nation(page, nation))
            .collect()
    }

    /// Player pages whose `nation` field points at the nation page `nation`, by title.
    pub(crate) fn members_of_nation(&self, nation: Uuid) -> Vec<&PageSummary> {
        let mut members: Vec<&PageSummary> = self
            .pages
            .iter()
            .filter(|page| match &page.frontmatter.data {
                PageData::Player(meta) => meta
                    .nation
                    .as_deref()
                    .is_some_and(|link| self.resolve_title(link) == Some(nation)),
                _ => false,
            })
            .collect();
        members.sort_by_key(|page| page.frontmatter.title.to_lowercase());
        members
    }

    pub(crate) fn save_page(
        &mut self,
        id: Uuid,
        mut frontmatter: Frontmatter,
        body: &str,
    ) -> Result<SavedPage> {
        frontmatter.normalize();
        let (old_title, old_path) = {
            let summary = self
                .summary(id)
                .ok_or_else(|| MotError::new("page is not in the project"))?;
            (summary.frontmatter.title.clone(), summary.path.clone())
        };
        // Project settings belong on the root note only.
        if !self.is_root_page(&old_path)
            && let Some(note) = frontmatter.note_mut()
        {
            note.current_day = None;
        }
        if frontmatter.title.is_empty() {
            return Err(MotError::new("title cannot be empty"));
        }
        if frontmatter.title != old_title && self.title_taken(&frontmatter.title, Some(id)) {
            return Err(MotError::new("another page already uses that title"));
        }
        let mut body = body.to_owned();
        if frontmatter.title != old_title {
            let new_title = frontmatter.title.clone();
            body = rewrite_wiki_links(&body, &old_title, &new_title);
            rewrite_title_fields(&mut frontmatter, &old_title, &new_title);
            self.rewrite_other_pages(id, &old_title, &new_title)?;
        }
        let old_body = Page::load(&old_path)?.body.contents();
        let blame = reblame(
            &old_body,
            self.blame.spans(id),
            &body,
            self.meta.author.as_ref(),
        );
        let path = self.destination_path(&old_path, &frontmatter.title);
        write_page(&path, &frontmatter, &body)?;
        if path != old_path {
            fs::remove_file(&old_path)?;
        }
        self.blame.set(id, blame.clone());
        self.blame.save(&self.root)?;
        self.rescan()?;
        Ok(SavedPage {
            path,
            frontmatter,
            body,
            blame,
        })
    }

    pub(crate) fn create_page(
        &mut self,
        parent: &Path,
        mut frontmatter: Frontmatter,
        body: &str,
    ) -> Result<Uuid> {
        frontmatter.normalize();
        if frontmatter.title.is_empty() {
            return Err(MotError::new("title cannot be empty"));
        }
        if self.title_taken(&frontmatter.title, None) {
            return Err(MotError::new("another page already uses that title"));
        }
        fs::create_dir_all(parent)?;
        let path = page_file_path(parent, &frontmatter.title, None);
        let id = frontmatter.id;
        write_page(&path, &frontmatter, body)?;
        self.rescan()?;
        Ok(id)
    }

    pub(crate) fn ensure_section(&mut self, name: &str) -> Result<PathBuf> {
        let dir = self.root.join(name);
        if !dir.exists() {
            fs::create_dir_all(&dir)?;
            write_page(
                &dir.join("index.md"),
                &Frontmatter::note(section_title(name)),
                "",
            )?;
            self.rescan()?;
        }
        Ok(dir)
    }

    pub(crate) fn create_folder(&mut self, parent_rel: &Path, name: &str) -> Result<Uuid> {
        let name = name.trim();
        if !valid_folder_name(name) {
            return Err(MotError::new(
                "folder name cannot be empty or contain path separators",
            ));
        }
        let dir = self.root.join(parent_rel).join(name);
        if dir.exists() {
            return Err(MotError::new("folder already exists"));
        }
        fs::create_dir(&dir)?;
        let frontmatter = Frontmatter::note(name.to_owned());
        let id = frontmatter.id;
        write_page(&dir.join("index.md"), &frontmatter, "")?;
        self.rescan()?;
        Ok(id)
    }

    pub(crate) fn delete_page(&mut self, id: Uuid) -> Result<()> {
        let path = self
            .summary(id)
            .ok_or_else(|| MotError::new("page is not in the project"))?
            .path
            .clone();
        fs::remove_file(path)?;
        self.blame.remove(id);
        self.blame.save(&self.root)?;
        self.rescan()?;
        Ok(())
    }

    pub(crate) fn delete_folder(&mut self, relative: &Path) -> Result<()> {
        if relative.as_os_str().is_empty() {
            return Err(MotError::new("cannot delete the project root"));
        }
        let absolute = self.root.join(relative);
        if absolute == self.root {
            return Err(MotError::new("cannot delete the project root"));
        }
        let ids: Vec<Uuid> = self
            .pages
            .iter()
            .filter(|page| self.relative(&page.path).starts_with(relative))
            .map(|page| page.frontmatter.id)
            .collect();
        fs::remove_dir_all(absolute)?;
        for id in ids {
            self.blame.remove(id);
        }
        self.blame.save(&self.root)?;
        self.rescan()?;
        Ok(())
    }

    /// The page whose file sits at `relative`, compared component by component.
    pub(crate) fn page_by_relative(&self, relative: &Path) -> Option<&PageSummary> {
        self.pages.iter().find(|page| {
            self.relative(&page.path)
                .components()
                .eq(relative.components())
        })
    }

    pub(crate) fn has_relative(&self, relative: &Path) -> bool {
        self.page_by_relative(relative).is_some()
    }

    /// Whether `source`'s page at `relative` is missing, identical, or different.
    ///
    /// Identical means the title, structured fields, and body match. Page ids
    /// are allowed to differ.
    pub(crate) fn aggregate_status(&self, source: &Project, relative: &Path) -> AggregateStatus {
        let Some(ours) = self.page_by_relative(relative) else {
            return AggregateStatus::Missing;
        };
        let Some(theirs) = source.page_by_relative(relative) else {
            return AggregateStatus::Missing;
        };
        if ours.content == theirs.content {
            AggregateStatus::Same
        } else {
            AggregateStatus::Different
        }
    }

    /// Copy a page from `source` onto the same relative path.
    ///
    /// A page id that this project already uses is replaced. A title that
    /// another page already uses gets the source author's name appended.
    pub(crate) fn import_page(&mut self, source: &Project, page_id: Uuid) -> Result<Uuid> {
        let summary = source
            .summary(page_id)
            .ok_or_else(|| MotError::new("page is not in the imported project"))?;
        let relative = source.relative(&summary.path);
        if !is_safe_relative(&relative) {
            return Err(MotError::new("page path is outside the project"));
        }
        if self.page_by_relative(&relative).is_some() {
            return Err(MotError::new("a page at that path already exists"));
        }
        let page = Page::load(&summary.path)?;
        let mut frontmatter = page.frontmatter.clone();
        if self.contains(frontmatter.id) {
            frontmatter.id = Uuid::new_v4();
        }
        if self.title_taken(&frontmatter.title, None) {
            let author = source
                .meta
                .author
                .as_ref()
                .map(|author| author.name.as_str())
                .unwrap_or("imported");
            frontmatter.title = self.unique_import_title(&frontmatter.title, author);
        }
        let destination = self.root.join(&relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = page.body.contents();
        write_page(&destination, &frontmatter, &body)?;
        let spans = source.blame.spans_for_import(
            page_id,
            split_lines(&body).len(),
            source.meta.author.as_ref(),
        );
        self.blame.set(frontmatter.id, spans);
        self.blame.save(&self.root)?;
        self.rescan()?;
        Ok(frontmatter.id)
    }

    /// Append the chosen source lines to the base page at the same relative path.
    ///
    /// Existing lines keep their authors. The appended lines keep the source
    /// page's blame, or the source author when that page has none.
    pub(crate) fn append_imported_lines(
        &mut self,
        source: &Project,
        page_id: Uuid,
        indexes: &[usize],
    ) -> Result<Uuid> {
        let summary = source
            .summary(page_id)
            .ok_or_else(|| MotError::new("page is not in the imported project"))?;
        let relative = source.relative(&summary.path);
        let base = self
            .page_by_relative(&relative)
            .ok_or_else(|| MotError::new("base project has no page at that path"))?;
        let base_id = base.frontmatter.id;
        let base_path = base.path.clone();
        let source_page = Page::load(&summary.path)?;
        let source_lines = split_lines(&source_page.body.contents());
        let mut indexes: Vec<usize> = indexes
            .iter()
            .copied()
            .filter(|index| *index < source_lines.len())
            .collect();
        indexes.sort_unstable();
        indexes.dedup();
        if indexes.is_empty() {
            return Err(MotError::new("select a line to append"));
        }
        let picked: Vec<String> = indexes
            .iter()
            .map(|index| source_lines[*index].clone())
            .collect();
        let picked_authors = source.blame.authors_for_lines(
            page_id,
            &indexes,
            source_lines.len(),
            source.meta.author.as_ref(),
        );
        let base_page = Page::load(&base_path)?;
        let old_body = base_page.body.contents();
        let (new_body, start) = append_body(&old_body, &picked);
        write_page(&base_path, &base_page.frontmatter, &new_body)?;
        let mut authors = self.blame.expand(base_id, split_lines(&old_body).len());
        while authors.len() < start {
            authors.push(None);
        }
        authors.extend(picked_authors);
        self.blame.set(base_id, compress(&authors));
        self.blame.save(&self.root)?;
        self.rescan()?;
        Ok(base_id)
    }

    fn unique_import_title(&self, title: &str, author: &str) -> String {
        let candidate = format!("{title} ({author})");
        if !self.title_taken(&candidate, None) {
            return candidate;
        }
        for suffix in 2..10_000 {
            let next = format!("{candidate} {suffix}");
            if !self.title_taken(&next, None) {
                return next;
            }
        }
        format!("{candidate} {}", Uuid::new_v4())
    }

    pub(crate) fn rename_folder(&mut self, relative: &Path, name: &str) -> Result<()> {
        let name = name.trim();
        if relative.as_os_str().is_empty() {
            return Err(MotError::new("cannot rename the project root"));
        }
        if !valid_folder_name(name) {
            return Err(MotError::new(
                "folder name cannot be empty or contain path separators",
            ));
        }
        let absolute = self.root.join(relative);
        let Some(parent) = absolute.parent() else {
            return Err(MotError::new("folder has no parent"));
        };
        let destination = parent.join(name);
        if destination.exists() {
            return Err(MotError::new("a folder with that name already exists"));
        }
        fs::rename(&absolute, &destination)?;
        self.rescan()?;
        Ok(())
    }

    /// Move a leaf note into `dest_rel` (relative to the project root). Folder
    /// index pages stay with their folder; empty `dest_rel` is the project root.
    pub(crate) fn move_page(&mut self, id: Uuid, dest_rel: &Path) -> Result<()> {
        if !dest_rel.as_os_str().is_empty() && !is_safe_relative(dest_rel) {
            return Err(MotError::new("destination is outside the project"));
        }
        let (old_path, title) = {
            let summary = self
                .summary(id)
                .ok_or_else(|| MotError::new("page is not in the project"))?;
            (
                summary.path.clone(),
                summary.frontmatter.title.clone(),
            )
        };
        if old_path.file_name().is_some_and(|name| name == "index.md") {
            return Err(MotError::new(
                "folder notes cannot be moved; rename or move the folder instead",
            ));
        }
        let dest_dir = self.root.join(dest_rel);
        if !dest_dir.is_dir() {
            return Err(MotError::new("destination folder does not exist"));
        }
        let new_path = page_file_path(&dest_dir, &title, Some(&old_path));
        if new_path == old_path {
            return Ok(());
        }
        fs::rename(&old_path, &new_path)?;
        self.rescan()?;
        Ok(())
    }

    fn destination_path(&self, current: &Path, title: &str) -> PathBuf {
        if current.file_name().is_some_and(|name| name == "index.md") {
            return current.to_path_buf();
        }
        let parent = current.parent().unwrap_or(self.root.as_path());
        page_file_path(parent, title, Some(current))
    }

    fn rewrite_other_pages(&self, except: Uuid, old: &str, new: &str) -> Result<()> {
        let others: Vec<PathBuf> = self
            .pages
            .iter()
            .filter(|page| page.frontmatter.id != except)
            .map(|page| page.path.clone())
            .collect();
        for path in others {
            rewrite_file(&path, old, new)?;
        }
        Ok(())
    }
}

fn is_safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

fn rewrite_file(path: &Path, old: &str, new: &str) -> Result<()> {
    let page = Page::load(path)?;
    let original = page.body.contents();
    let body = rewrite_wiki_links(&original, old, new);
    let mut frontmatter = page.frontmatter.clone();
    rewrite_title_fields(&mut frontmatter, old, new);
    if frontmatter != page.frontmatter || body != original {
        write_page(path, &frontmatter, &body)?;
    }
    Ok(())
}

fn content_stamp(frontmatter: &Frontmatter, body: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    frontmatter.title.hash(&mut hasher);
    format!("{:?}", frontmatter.data).hash(&mut hasher);
    body.hash(&mut hasher);
    hasher.finish()
}

fn write_page(path: &Path, frontmatter: &Frontmatter, body: &str) -> Result<()> {
    Page {
        path: path.to_path_buf(),
        frontmatter: frontmatter.clone(),
        body: TextBuf::from_string(body),
    }
    .write()
}

fn write_scaffold(root: &Path, name: &str) -> Result<()> {
    write_page(
        &root.join("index.md"),
        &Frontmatter::note(name.to_owned()),
        "",
    )?;
    write_page(
        &root.join(NATIONS_DIR).join("index.md"),
        &Frontmatter::note("Nations".to_owned()),
        "",
    )?;
    write_page(
        &root.join(PLAYERS_DIR).join("index.md"),
        &Frontmatter::note("Players".to_owned()),
        "",
    )?;
    write_page(
        &root.join(EVENTS_DIR).join("index.md"),
        &Frontmatter::note("Events".to_owned()),
        "",
    )?;
    Ok(())
}

fn walk(dir: &Path, pages: &mut Vec<PageSummary>, warnings: &mut Vec<String>) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        if name == "project.json" || name.to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            walk(&path, pages, warnings)?;
        } else if path.extension().is_some_and(|ext| ext == "md") {
            match Page::load(&path) {
                Ok(page) => pages.push(PageSummary {
                    content: content_stamp(&page.frontmatter, &page.body.contents()),
                    path,
                    frontmatter: page.frontmatter,
                }),
                Err(err) => warnings.push(format!("{}: {err}", path.display())),
            }
        }
    }
    Ok(())
}

/// List `maps/*/map.json`. Unreadable maps become warnings instead of errors.
fn scan_maps(maps_root: &Path, warnings: &mut Vec<String>) -> Vec<MapSummary> {
    let Ok(entries) = fs::read_dir(maps_root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join(crate::backend::map::MAP_FILE).is_file())
        .collect();
    dirs.sort();
    let mut maps = Vec::new();
    for dir in dirs {
        let Some(slug) = dir
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        match read_meta(&dir).and_then(|meta| Ok((meta, read_claims(&dir)?))) {
            Ok((meta, claims)) => maps.push(MapSummary {
                slug,
                meta,
                counts: claims.counts(),
                block_area: claims.block_area(),
            }),
            Err(err) => warnings.push(format!("{}: {err}", dir.display())),
        }
    }
    maps
}

fn unique_dir_slug(parent: &Path, slug: &str) -> String {
    if !parent.join(slug).exists() {
        return slug.to_owned();
    }
    for suffix in 2..10_000 {
        let candidate = format!("{slug}-{suffix}");
        if !parent.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{slug}-{}", Uuid::new_v4())
}

fn duplicate_warnings(pages: &[PageSummary]) -> Vec<String> {
    let mut first = BTreeMap::new();
    let mut warnings = Vec::new();
    for page in pages {
        let key = page.frontmatter.title.to_lowercase();
        if let Some(existing) = first.get(&key) {
            warnings.push(format!(
                "Duplicate title \"{}\" (also used by {existing})",
                page.frontmatter.title
            ));
        } else {
            first.insert(key, page.frontmatter.title.clone());
        }
    }
    warnings
}

fn event_mentions_nation(page: &PageSummary, nation: &str) -> bool {
    let PageData::Event(meta) = &page.frontmatter.data else {
        return false;
    };
    meta.nations
        .iter()
        .any(|name| name.eq_ignore_ascii_case(nation))
        || meta.location.eq_ignore_ascii_case(nation)
        || meta
            .participants
            .iter()
            .any(|name| name.eq_ignore_ascii_case(nation))
}

fn section_title(name: &str) -> String {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut title = first.to_uppercase().collect::<String>();
    title.push_str(chars.as_str());
    title
}

fn valid_folder_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".."
}

fn page_file_path(dir: &Path, title: &str, current: Option<&Path>) -> PathBuf {
    let mut slug = slugify(title);
    if slug == "index" {
        slug = "index-page".to_owned();
    }
    unique_file(dir, &slug, current)
}

fn unique_file(dir: &Path, slug: &str, current: Option<&Path>) -> PathBuf {
    let direct = dir.join(format!("{slug}.md"));
    if current.is_some_and(|path| path == direct) || !direct.exists() {
        return direct;
    }
    for suffix in 2..10_000 {
        let candidate = dir.join(format!("{slug}-{suffix}.md"));
        if current.is_some_and(|path| path == candidate) || !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{slug}-{}.md", Uuid::new_v4()))
}

fn slugify(title: &str) -> String {
    let mut slug = String::new();
    let mut hyphen = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            hyphen = false;
        } else if !hyphen && !slug.is_empty() {
            slug.push('-');
            hyphen = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "page".to_owned()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests {
    use super::{AggregateStatus, NATIONS_DIR, PLAYERS_DIR, Project};
    use crate::backend::page::{PageData, PageKind};
    use std::fs;
    use std::path::PathBuf;
    use uuid::Uuid;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("mot-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn map_create_save_reload_and_delete() {
        use crate::backend::map::{ChunkPos, ClaimLayer};

        let dir = TempDir::new();
        let mut project = Project::create(&dir.0, "Campaign", None, crate::backend::test_author())
            .expect("create");
        let source = dir.0.join("export.png");
        image::RgbaImage::new(64, 48)
            .save(&source)
            .expect("write png");

        let slug = project
            .create_map("Overworld", &source, 1.0, [-32.0, -24.0], "Overworld")
            .expect("create map");
        assert_eq!(slug, "overworld");
        assert!(
            project
                .map_dir(&slug)
                .expect("dir")
                .join("base.png")
                .is_file()
        );
        assert_eq!(project.maps().len(), 1);
        assert_eq!(project.maps()[0].meta.image_size, [64, 48]);
        assert!(
            project
                .create_map("Bad", &dir.0.join("notes.txt"), 1.0, [0.0, 0.0], "")
                .is_err(),
            "non-image extensions are rejected"
        );
        assert!(
            project
                .create_map("Zero", &source, 0.0, [0.0, 0.0], "")
                .is_err(),
            "scale must be positive"
        );
        assert_eq!(
            project.maps().len(),
            1,
            "failed imports leave nothing behind"
        );

        let again = project
            .create_map("Overworld", &source, 2.0, [0.0, 0.0], "")
            .expect("second map");
        assert_eq!(again, "overworld-2");

        let nation = project
            .create_page(
                &dir.0.join(NATIONS_DIR),
                crate::backend::page::Frontmatter::nation("Rome".to_owned()),
                "",
            )
            .expect("nation");
        let mut doc = project.load_map(&slug).expect("load");
        assert!(doc.claims.is_empty());
        doc.claims.set(ChunkPos::new(-1, -1), Some(nation));
        doc.claims.set(ChunkPos::new(0, -1), Some(nation));
        doc.meta.px_per_block = 4.0;
        project
            .save_map(&slug, &doc.meta, &doc.claims)
            .expect("save");
        assert_eq!(project.maps()[0].counts.get(&nation), Some(&2));
        assert_eq!(project.maps()[0].block_area.get(&nation), Some(&512));

        let reopened = Project::open(&dir.0).expect("reopen");
        let reloaded = reopened.load_map(&slug).expect("reload");
        assert_eq!(reloaded.meta.px_per_block, 4.0);
        let expected: ClaimLayer = doc.claims;
        assert_eq!(reloaded.claims, expected);
        assert_eq!(reopened.nations().len(), 1);
        assert_eq!(reopened.nations()[0].id, nation);

        project.delete_map(&slug).expect("delete");
        assert_eq!(project.maps().len(), 1);
        assert!(project.maps().iter().all(|map| map.slug != slug));
    }

    #[test]
    fn rename_rewrites_links_and_nation_field() {
        let dir = TempDir::new();
        let mut project = Project::create(&dir.0, "Campaign", None, crate::backend::test_author())
            .expect("create");
        let rome = project
            .create_page(
                &dir.0.join(NATIONS_DIR),
                crate::backend::page::Frontmatter::nation("Rome".to_owned()),
                "Ruled by [[Caesar]].\n",
            )
            .expect("rome");
        let mut caesar = crate::backend::page::Frontmatter::player("Caesar".to_owned());
        caesar.player_mut().expect("player").nation = Some("Rome".to_owned());
        let player_id = project
            .create_page(&dir.0.join(PLAYERS_DIR), caesar, "Citizen of [[Rome]].\n")
            .expect("player");

        let loaded = project.load_page(player_id).expect("load");
        let mut renamed = loaded.frontmatter.clone();
        renamed.title = "Julius".to_owned();
        project
            .save_page(player_id, renamed, &loaded.body.contents())
            .expect("rename player");

        let rome_page = project.load_page(rome).expect("reload rome");
        assert!(rome_page.body.contents().contains("[[Julius]]"));
        assert!(!rome_page.body.contents().contains("[[Caesar]]"));

        let mut rome_fm = rome_page.frontmatter.clone();
        rome_fm.title = "Italia".to_owned();
        project
            .save_page(rome, rome_fm, &rome_page.body.contents())
            .expect("rename nation");
        let player = project.load_page(player_id).expect("reload player");
        assert!(player.body.contents().contains("[[Italia]]"));
        match player.frontmatter.data {
            PageData::Player(ref meta) => assert_eq!(meta.nation.as_deref(), Some("Italia")),
            other => panic!("expected player, got {other:?}"),
        }
        assert_eq!(player.frontmatter.kind(), PageKind::Player);
        let members = project.members_of_nation(rome);
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].frontmatter.id, player_id);
    }

    #[test]
    fn members_of_nation_lists_only_matching_players() {
        let dir = TempDir::new();
        let mut project = Project::create(&dir.0, "Campaign", None, crate::backend::test_author())
            .expect("create");
        let mut make_nation = |title: &str| {
            project
                .create_page(
                    &dir.0.join(NATIONS_DIR),
                    crate::backend::page::Frontmatter::nation(title.to_owned()),
                    "",
                )
                .expect("nation")
        };
        let rome = make_nation("Rome");
        let carthage = make_nation("Carthage");
        for (name, nation) in [
            ("Zeno", Some("rome")),
            ("Brutus", Some("Rome")),
            ("Hannibal", Some("Carthage")),
            ("Drifter", None),
        ] {
            let mut fm = crate::backend::page::Frontmatter::player(name.to_owned());
            fm.player_mut().expect("player").nation = nation.map(str::to_owned);
            project
                .create_page(&dir.0.join(PLAYERS_DIR), fm, "")
                .expect("player");
        }
        let titles = |id| {
            project
                .members_of_nation(id)
                .iter()
                .map(|page| page.frontmatter.title.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(rome), ["Brutus", "Zeno"]);
        assert_eq!(titles(carthage), ["Hannibal"]);
    }

    fn author(name: &str, color: [u8; 3]) -> crate::backend::Author {
        crate::backend::Author::new(name, color).expect("author")
    }

    #[test]
    fn projects_without_an_author_still_open() {
        let dir = TempDir::new();
        fs::write(dir.0.join("project.json"), r#"{"schema":1,"name":"Old"}"#).expect("meta");
        let project = Project::open(&dir.0).expect("open");
        assert!(project.meta.author.is_none());
        assert_eq!(project.meta.name, "Old");
        assert_eq!(project.current_day(), None);
    }

    #[test]
    fn current_day_lives_on_the_root_note() {
        let dir = TempDir::new();
        let mut project = Project::create(&dir.0, "Campaign", None, crate::backend::test_author())
            .expect("create");
        assert_eq!(project.current_day(), None);
        let root = project.root_page().expect("root").frontmatter.id;
        let loaded = project.load_page(root).expect("load");
        let mut frontmatter = loaded.frontmatter.clone();
        frontmatter.note_mut().expect("note").current_day = Some(7);
        project
            .save_page(root, frontmatter, &loaded.body.contents())
            .expect("save");
        assert_eq!(project.current_day(), Some(7));

        // Folder notes cannot keep a current day.
        let folder = project
            .create_folder(std::path::Path::new(""), "Side")
            .expect("folder");
        let folder_page = project.load_page(folder).expect("folder page");
        let mut side = folder_page.frontmatter.clone();
        side.note_mut().expect("note").current_day = Some(99);
        project
            .save_page(folder, side, &folder_page.body.contents())
            .expect("save folder");
        assert_eq!(
            project
                .load_page(folder)
                .expect("reload")
                .frontmatter
                .note_mut()
                .expect("note")
                .current_day,
            None
        );
        assert_eq!(project.current_day(), Some(7));
    }

    #[test]
    fn saving_a_page_blames_only_the_lines_that_changed() {
        let dir = TempDir::new();
        let mut project = Project::create(&dir.0, "Campaign", None, author("Ada", [196, 92, 38]))
            .expect("create");
        let id = project
            .create_page(
                &dir.0.join(NATIONS_DIR),
                crate::backend::page::Frontmatter::note("Rome".to_owned()),
                "alpha\nbeta",
            )
            .expect("page");
        project
            .save_page(
                id,
                project.summary(id).expect("summary").frontmatter.clone(),
                "alpha\nbeta\ngamma",
            )
            .expect("save");
        let spans = project.blame.spans(id);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].start, 2);
        assert_eq!(spans[0].end, 3);
        assert_eq!(spans[0].name, "Ada");
        project.delete_page(id).expect("delete");
        assert!(project.blame.spans(id).is_empty());
        assert!(
            Project::open(&dir.0)
                .expect("reopen")
                .blame
                .spans(id)
                .is_empty()
        );
    }

    #[test]
    fn import_matches_relative_paths_and_keeps_titles_and_ids_unique() {
        let base_dir = TempDir::new();
        let source_dir = TempDir::new();
        let mut base =
            Project::create(&base_dir.0, "Base", None, author("Ada", [196, 92, 38])).expect("base");
        let mut source =
            Project::create(&source_dir.0, "Source", None, author("Bea", [40, 90, 160]))
                .expect("source");

        let shared_id = Uuid::new_v4();
        let mut taken = crate::backend::page::Frontmatter::note("Taken".to_owned());
        taken.id = shared_id;
        base.create_page(&base_dir.0, taken, "already here")
            .expect("taken");

        let mut colliding = crate::backend::page::Frontmatter::note("Taken".to_owned());
        colliding.id = shared_id;
        let imported_id = source
            .create_page(
                &source_dir.0.join(NATIONS_DIR),
                colliding,
                "from bea\nsecond",
            )
            .expect("source page");
        assert!(!base.has_relative(std::path::Path::new("Nations/taken.md")));

        let copied = base.import_page(&source, imported_id).expect("import");
        assert_ne!(copied, shared_id);
        assert!(base.has_relative(std::path::Path::new("Nations/taken.md")));
        let page = base.load_page(copied).expect("load");
        assert_eq!(page.frontmatter.title, "Taken (Bea)");
        assert_eq!(page.body.contents(), "from bea\nsecond");
        let spans = base.blame.spans(copied);
        assert_eq!(spans.len(), 1);
        assert_eq!(
            (spans[0].start, spans[0].end, spans[0].name.as_str()),
            (0, 2, "Bea")
        );

        let again = base.import_page(&source, imported_id);
        assert!(again.is_err(), "the same path cannot be copied twice");
    }

    #[test]
    fn append_keeps_existing_blame_and_adds_the_source_lines() {
        let base_dir = TempDir::new();
        let source_dir = TempDir::new();
        let mut base =
            Project::create(&base_dir.0, "Base", None, author("Ada", [196, 92, 38])).expect("base");
        let source = Project::create(&source_dir.0, "Source", None, author("Bea", [40, 90, 160]))
            .expect("source");
        let base_id = base
            .create_page(
                &base_dir.0.join(NATIONS_DIR),
                crate::backend::page::Frontmatter::note("Rome".to_owned()),
                "keep",
            )
            .expect("base page");
        base.save_page(
            base_id,
            base.summary(base_id).expect("summary").frontmatter.clone(),
            "keep\nours",
        )
        .expect("blame the second line");
        let mut source = source;
        let source_id = source
            .create_page(
                &source_dir.0.join(NATIONS_DIR),
                crate::backend::page::Frontmatter::note("Rome".to_owned()),
                "skip\ntake\nalso",
            )
            .expect("source page");
        assert!(
            base.has_relative(&source.relative(&source.summary(source_id).expect("summary").path))
        );

        base.append_imported_lines(&source, source_id, &[2, 1])
            .expect("append");
        let page = base.load_page(base_id).expect("reload");
        assert_eq!(page.body.contents(), "keep\nours\n\ntake\nalso");
        let expanded = base.blame.expand(base_id, 5);
        let names: Vec<_> = expanded
            .iter()
            .map(|author| author.as_ref().map(|author| author.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![None, Some("Ada"), None, Some("Bea"), Some("Bea")]
        );
    }

    #[test]
    fn aggregate_status_ignores_page_id_and_flags_body_changes() {
        let base_dir = TempDir::new();
        let source_dir = TempDir::new();
        let mut base =
            Project::create(&base_dir.0, "Base", None, author("Ada", [196, 92, 38])).expect("base");
        let mut source =
            Project::create(&source_dir.0, "Source", None, author("Bea", [40, 90, 160]))
                .expect("source");
        base.create_page(
            &base_dir.0.join(NATIONS_DIR),
            crate::backend::page::Frontmatter::note("Rome".to_owned()),
            "same text",
        )
        .expect("base page");
        let source_id = source
            .create_page(
                &source_dir.0.join(NATIONS_DIR),
                crate::backend::page::Frontmatter::note("Rome".to_owned()),
                "same text",
            )
            .expect("source page");
        let relative = source.relative(&source.summary(source_id).expect("summary").path);
        assert_eq!(
            base.aggregate_status(&source, &relative),
            AggregateStatus::Same
        );

        source
            .save_page(
                source_id,
                source.summary(source_id).expect("summary").frontmatter.clone(),
                "changed text",
            )
            .expect("edit");
        assert_eq!(
            base.aggregate_status(&source, &relative),
            AggregateStatus::Different
        );
        assert_eq!(
            base.aggregate_status(&source, std::path::Path::new("Nations/missing.md")),
            AggregateStatus::Missing
        );
    }

    #[test]
    fn move_page_relocates_leaf_note_and_rejects_folder_index() {
        let dir = TempDir::new();
        let mut project = Project::create(&dir.0, "Campaign", None, crate::backend::test_author())
            .expect("create");
        let note = project
            .create_page(
                &dir.0.join(NATIONS_DIR),
                crate::backend::page::Frontmatter::note("Rome".to_owned()),
                "body",
            )
            .expect("note");
        let folder = project
            .create_folder(std::path::Path::new(""), "Archive")
            .expect("folder");

        project
            .move_page(note, std::path::Path::new("Archive"))
            .expect("move");
        let moved = project.summary(note).expect("summary");
        assert_eq!(
            project.relative(&moved.path),
            std::path::Path::new("Archive/rome.md")
        );
        assert!(moved.path.is_file());
        assert!(!dir.0.join(NATIONS_DIR).join("rome.md").exists());

        project
            .move_page(note, std::path::Path::new(""))
            .expect("move to root");
        assert_eq!(
            project.relative(&project.summary(note).expect("summary").path),
            std::path::Path::new("rome.md")
        );

        assert!(
            project
                .move_page(folder, std::path::Path::new(NATIONS_DIR))
                .is_err(),
            "index.md folder notes cannot be dragged as files"
        );
    }
}
