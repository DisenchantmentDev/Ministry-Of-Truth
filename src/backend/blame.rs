//! Per-line authorship stored in `blame.json` beside `project.json`.
//!
//! Spans are half-open indexes into body lines (frontmatter is not blamed) and
//! are keyed by page id, so a rename that moves the file keeps the attribution.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use similar::{ChangeTag, TextDiff};
use uuid::Uuid;

use crate::backend::error::{MotError, Result};
use crate::backend::nation::{format_hex_color, parse_hex_color};

const SCHEMA: u32 = 1;
const FILE_NAME: &str = "blame.json";

/// Fallback swatch when a project has no author color yet.
pub(crate) const DEFAULT_AUTHOR_COLOR: [u8; 3] = [196, 92, 38];

/// Neutral tree mark when a page's lines come from more than one author.
pub(crate) const MIXED_BLAME_COLOR: [u8; 3] = [150, 150, 150];

/// The person a project belongs to, written into `project.json`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Author {
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
}

impl Author {
    pub(crate) fn new(name: impl Into<String>, color: [u8; 3]) -> Result<Self> {
        let name = name.into();
        let name = name.trim();
        if name.is_empty() {
            return Err(MotError::new("author name cannot be empty"));
        }
        Ok(Self {
            name: name.to_owned(),
            color: format_hex_color(color),
        })
    }

    pub(crate) fn rgb(&self) -> [u8; 3] {
        parse_hex_color(&self.color).unwrap_or([128, 128, 128])
    }
}

/// One run of consecutive body lines written by the same author.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlameSpan {
    pub start: usize,
    pub end: usize,
    pub name: String,
    pub color: String,
}

impl BlameSpan {
    fn author(&self) -> Author {
        Author {
            name: self.name.clone(),
            color: self.color.clone(),
        }
    }

    fn covering(author: &Author, start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            name: author.name.clone(),
            color: author.color.clone(),
        }
    }
}

/// How a page should be marked in the base tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlameMark {
    /// No attributed lines.
    None,
    /// Every attributed line belongs to this author.
    One(Author),
    /// More than one author.
    Mixed,
}

/// Blame for every page in one project.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlameFile {
    pub schema: u32,
    #[serde(default)]
    pub pages: BTreeMap<Uuid, Vec<BlameSpan>>,
}

impl Default for BlameFile {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            pages: BTreeMap::new(),
        }
    }
}

impl BlameFile {
    pub(crate) fn load(root: &Path) -> Result<Self> {
        let path = root.join(FILE_NAME);
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)?;
        let file: Self = serde_json::from_str(&text)?;
        if file.schema != SCHEMA {
            return Err(MotError::new(format!(
                "unsupported blame schema {}",
                file.schema
            )));
        }
        Ok(file)
    }

    pub(crate) fn save(&self, root: &Path) -> Result<()> {
        let path = root.join(FILE_NAME);
        if self.pages.is_empty() {
            if path.exists() {
                fs::remove_file(path)?;
            }
            return Ok(());
        }
        fs::write(path, serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }

    pub(crate) fn spans(&self, id: Uuid) -> &[BlameSpan] {
        self.pages.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }

    pub(crate) fn set(&mut self, id: Uuid, spans: Vec<BlameSpan>) {
        if spans.is_empty() {
            self.pages.remove(&id);
        } else {
            self.pages.insert(id, spans);
        }
    }

    pub(crate) fn remove(&mut self, id: Uuid) {
        self.pages.remove(&id);
    }

    /// One author per line. Missing and out-of-range lines are unattributed.
    pub(crate) fn expand(&self, id: Uuid, line_count: usize) -> Vec<Option<Author>> {
        expand_spans(self.spans(id), line_count)
    }

    /// Distinct authors across every page, in page-key then span order.
    pub(crate) fn authors(&self) -> Vec<Author> {
        let mut found = Vec::new();
        for spans in self.pages.values() {
            push_authors(&mut found, spans);
        }
        found
    }

    /// Distinct authors on one page, in first-seen order.
    pub(crate) fn page_authors(&self, id: Uuid) -> Vec<Author> {
        let mut found = Vec::new();
        push_authors(&mut found, self.spans(id));
        found
    }

    pub(crate) fn mark(&self, id: Uuid) -> BlameMark {
        let mut found: Option<Author> = None;
        for span in self.spans(id) {
            if span.start >= span.end {
                continue;
            }
            let author = span.author();
            match &found {
                None => found = Some(author),
                Some(existing) if existing != &author => return BlameMark::Mixed,
                Some(_) => {}
            }
        }
        match found {
            Some(author) => BlameMark::One(author),
            None => BlameMark::None,
        }
    }

    /// Authors for `indexes` into a source page.
    ///
    /// A page with no blame entry credits every line to `fallback` (the source
    /// project's author). Gaps inside an existing entry stay unattributed.
    pub(crate) fn authors_for_lines(
        &self,
        id: Uuid,
        indexes: &[usize],
        line_count: usize,
        fallback: Option<&Author>,
    ) -> Vec<Option<Author>> {
        let recorded = self.pages.contains_key(&id);
        let expanded = self.expand(id, line_count);
        indexes
            .iter()
            .map(|index| {
                if recorded {
                    expanded.get(*index).cloned().flatten()
                } else {
                    fallback.cloned()
                }
            })
            .collect()
    }

    /// Blame to store when a whole page is copied.
    ///
    /// Recorded spans are kept. A page that has never been blamed is credited
    /// entirely to `fallback`.
    pub(crate) fn spans_for_import(
        &self,
        id: Uuid,
        line_count: usize,
        fallback: Option<&Author>,
    ) -> Vec<BlameSpan> {
        if self.pages.contains_key(&id) {
            return self
                .spans(id)
                .iter()
                .filter(|span| span.start < line_count && span.start < span.end)
                .map(|span| BlameSpan {
                    end: span.end.min(line_count),
                    ..span.clone()
                })
                .collect();
        }
        match fallback {
            Some(author) if line_count > 0 => vec![BlameSpan::covering(author, 0, line_count)],
            _ => Vec::new(),
        }
    }
}

/// Body lines without their trailing newline. An empty body has no lines.
pub(crate) fn split_lines(body: &str) -> Vec<String> {
    if body.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = body.split('\n').map(str::to_owned).collect();
    if body.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// Line index of the body byte `index` (a `\n` belongs to the line it ends).
pub(crate) fn line_index_at(body: &str, index: usize) -> usize {
    let end = index.min(body.len());
    body[..end].bytes().filter(|byte| *byte == b'\n').count()
}

/// Append `extra` after a blank separator. Returns the body and the line index
/// where `extra` starts. An empty base gets the lines with no separator.
pub(crate) fn append_body(base: &str, extra: &[String]) -> (String, usize) {
    let mut lines = split_lines(base);
    let start = if lines.is_empty() {
        0
    } else {
        lines.push(String::new());
        lines.len()
    };
    lines.extend(extra.iter().cloned());
    (lines.join("\n"), start)
}

/// Authors for `new_body`, keeping authors of unchanged lines.
///
/// Inserted or edited lines belong to `local`. Lines with no previous author
/// stay unattributed when they are unchanged. `local` of `None` leaves new
/// lines unattributed too.
pub(crate) fn assign_lines(
    old_body: &str,
    old_spans: &[BlameSpan],
    new_body: &str,
    local: Option<&Author>,
) -> Vec<Option<Author>> {
    let old_lines = split_lines(old_body);
    let new_lines = split_lines(new_body);
    let previous = expand_spans(old_spans, old_lines.len());
    let old_refs: Vec<&str> = old_lines.iter().map(String::as_str).collect();
    let new_refs: Vec<&str> = new_lines.iter().map(String::as_str).collect();
    let diff = TextDiff::from_slices(&old_refs, &new_refs);
    let mut assigned = Vec::with_capacity(new_lines.len());
    for change in diff.iter_all_changes() {
        match change.tag() {
            ChangeTag::Equal => {
                let index = change.old_index().unwrap_or(0);
                assigned.push(previous.get(index).cloned().flatten());
            }
            ChangeTag::Insert => assigned.push(local.cloned()),
            ChangeTag::Delete => {}
        }
    }
    assigned
}

pub(crate) fn reblame(
    old_body: &str,
    old_spans: &[BlameSpan],
    new_body: &str,
    local: Option<&Author>,
) -> Vec<BlameSpan> {
    compress(&assign_lines(old_body, old_spans, new_body, local))
}

fn push_authors(found: &mut Vec<Author>, spans: &[BlameSpan]) {
    for span in spans {
        if span.start >= span.end {
            continue;
        }
        let author = span.author();
        if !found.contains(&author) {
            found.push(author);
        }
    }
}

fn expand_spans(spans: &[BlameSpan], line_count: usize) -> Vec<Option<Author>> {
    let mut lines = vec![None; line_count];
    for span in spans {
        let author = span.author();
        let end = span.end.min(line_count);
        for line in lines.iter_mut().take(end).skip(span.start) {
            *line = Some(author.clone());
        }
    }
    lines
}

pub(crate) fn compress(lines: &[Option<Author>]) -> Vec<BlameSpan> {
    let mut spans = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let Some(author) = lines[index].clone() else {
            index += 1;
            continue;
        };
        let start = index;
        index += 1;
        while lines.get(index).and_then(Option::as_ref) == Some(&author) {
            index += 1;
        }
        spans.push(BlameSpan::covering(&author, start, index));
    }
    spans
}

/// Two folders are the same project even when one path is relative.
pub(crate) fn same_folder(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

#[cfg(test)]
pub(crate) fn test_author() -> Author {
    Author::new("Tester", [120, 120, 120]).expect("author")
}

#[cfg(test)]
mod tests {
    use super::{Author, BlameFile, BlameSpan, append_body, assign_lines, reblame, split_lines};
    use uuid::Uuid;

    fn ada() -> Author {
        Author::new("Ada", [196, 92, 38]).expect("ada")
    }

    fn bea() -> Author {
        Author::new("Bea", [40, 90, 160]).expect("bea")
    }

    fn span(author: &Author, start: usize, end: usize) -> BlameSpan {
        BlameSpan::covering(author, start, end)
    }

    #[test]
    fn unchanged_lines_keep_their_author_and_edits_take_the_local_one() {
        let ada = ada();
        let bea = bea();
        let old = "alpha\nbeta\ngamma";
        let spans = vec![span(&ada, 0, 3)];
        let assigned = assign_lines(old, &spans, "alpha\nBETA\ngamma\ndelta", Some(&bea));
        let names: Vec<_> = assigned
            .iter()
            .map(|author| author.as_ref().map(|author| author.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![Some("Ada"), Some("Bea"), Some("Ada"), Some("Bea")]
        );
    }

    #[test]
    fn a_page_with_no_blame_stays_uncolored_except_where_it_changed() {
        let bea = bea();
        let assigned = assign_lines("alpha\nbeta", &[], "alpha\nbeta\ngamma", Some(&bea));
        assert!(assigned[0].is_none());
        assert!(assigned[1].is_none());
        assert_eq!(
            assigned[2].as_ref().map(|author| author.name.as_str()),
            Some("Bea")
        );
        assert!(reblame("alpha\nbeta", &[], "alpha\nbeta", Some(&bea)).is_empty());
    }

    #[test]
    fn deleting_a_line_shifts_the_authors_after_it() {
        let ada = ada();
        let bea = bea();
        let spans = vec![span(&ada, 0, 1), span(&bea, 1, 3)];
        let assigned = assign_lines("one\ntwo\nthree", &spans, "one\nthree", None);
        assert_eq!(assigned.len(), 2);
        assert_eq!(
            assigned[0].as_ref().map(|author| author.name.as_str()),
            Some("Ada")
        );
        assert_eq!(
            assigned[1].as_ref().map(|author| author.name.as_str()),
            Some("Bea")
        );
    }

    #[test]
    fn append_puts_a_blank_line_before_the_imported_text() {
        let (body, start) = append_body("keep", &["take".to_owned(), "this".to_owned()]);
        assert_eq!(body, "keep\n\ntake\nthis");
        assert_eq!(start, 2);
        assert_eq!(split_lines(&body).len(), 4);
        let (only, start) = append_body("", &["take".to_owned()]);
        assert_eq!(only, "take");
        assert_eq!(start, 0);
    }

    #[test]
    fn authors_lists_each_person_once() {
        let ada = ada();
        let bea = bea();
        let mut file = BlameFile::default();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        file.set(first, vec![span(&ada, 0, 2), span(&bea, 2, 4), span(&ada, 4, 5)]);
        file.set(second, vec![span(&bea, 0, 1)]);
        let mut names: Vec<_> = file
            .authors()
            .into_iter()
            .map(|author| author.name)
            .collect();
        names.sort();
        assert_eq!(names, ["Ada", "Bea"]);
        let page: Vec<_> = file
            .page_authors(first)
            .into_iter()
            .map(|author| author.name)
            .collect();
        assert_eq!(page, ["Ada", "Bea"]);
    }

    #[test]
    fn blame_roundtrip_and_import_fallback() {
        let ada = ada();
        let dir = std::env::temp_dir().join(format!("mot-blame-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let id = Uuid::new_v4();
        let mut file = BlameFile::default();
        file.set(id, vec![span(&ada, 0, 2)]);
        file.save(&dir).expect("save");
        let loaded = BlameFile::load(&dir).expect("load");
        assert_eq!(loaded.spans(id), file.spans(id));

        let fresh = Uuid::new_v4();
        let imported = loaded.spans_for_import(fresh, 3, Some(&ada));
        assert_eq!(imported, vec![span(&ada, 0, 3)]);
        let kept = loaded.spans_for_import(id, 4, Some(&bea()));
        assert_eq!(kept, vec![span(&ada, 0, 2)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
