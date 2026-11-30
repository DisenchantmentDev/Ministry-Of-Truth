//! Live markdown rendering: one surface that paints styled source.
//!
//! The page body string stays the source of truth. This module builds a
//! layout of blocks and runs with byte offsets so a later pass can map
//! caret, clicks, and edits onto that source. Preview mode stays on
//! `egui_commonmark`; this path is for interactive rendered editing.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{EventFilter, FontFamily, FontId, Galley, Sense, TextStyle};

use crate::backend::{
    Author, BlameSpan, Project, TemplateKind, assign_lines, line_index_at, suggest_link_titles,
};
use crate::frontend::UiAction;

/// Saved blame plus the local author, so the gutter can follow unsaved edits.
pub(crate) struct BlamePaint<'a> {
    pub saved_body: &'a str,
    pub spans: &'a [BlameSpan],
    pub local: Option<&'a Author>,
}

const TEXT_PAD: f32 = 4.0;
const GUTTER_WIDTH: f32 = 8.0;

/// Most rows the `[[` suggestion popup shows.
const MAX_SUGGESTIONS: usize = 8;

/// Per-session caret and focus for the live markdown surface.
#[derive(Debug, Clone, Default)]
pub struct LiveMarkdownState {
    /// Byte offset into the page body.
    pub cursor: usize,
    /// Fixed end of the selection; the caret is the moving end.
    /// No selection when `None` or equal to `cursor`.
    anchor: Option<usize>,
    /// True after the surface was clicked this session.
    pub focused: bool,
    /// Preferred X for up/down moves, in galley-local coordinates.
    preferred_x: Option<f32>,
    /// Highlighted row in the `[[` suggestion popup.
    suggestion_selected: usize,
    /// The `[[` and query the highlight belongs to; the highlight resets when it changes.
    suggestion_key: Option<(usize, String)>,
    /// Byte offset of a `[[` whose popup the user dismissed with Escape.
    suggestion_dismissed: Option<usize>,
}

/// Inclusive-exclusive byte range into the source body.
pub type SourceRange = Range<usize>;

/// Inline style of a contiguous source slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    Plain,
    Emphasis,
    Strong,
    Code,
    WikiLink,
}

/// One styled span inside a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRun {
    pub range: SourceRange,
    pub kind: RunKind,
}

/// Block-level markdown shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading(u8),
    Empty,
}

/// One block with its inline runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub range: SourceRange,
    pub kind: BlockKind,
    pub runs: Vec<TextRun>,
}

/// Layout rebuilt from the current body each frame (or when dirty).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentLayout {
    pub blocks: Vec<Block>,
}

/// Stable id of the editing surface, so focus can be checked before it is drawn.
fn surface_id(ui: &egui::Ui) -> egui::Id {
    ui.make_persistent_id("live_markdown_surface")
}

/// Draw the live markdown surface and apply basic source edits.
pub(crate) fn show(
    ui: &mut egui::Ui,
    project: &Project,
    parent: &Path,
    body: &mut String,
    state: &mut LiveMarkdownState,
    blame: Option<BlamePaint<'_>>,
) -> UiAction {
    let cursor_before = state.cursor;
    // Keys go to the surface only while egui focus is on it. `state.focused`
    // alone is not enough: clicking a header field moves egui focus there,
    // and the body would otherwise keep receiving the same keystrokes.
    let id = surface_id(ui);
    if state.focused && !ui.memory(|memory| memory.has_focus(id)) {
        state.focused = false;
        state.preferred_x = None;
    }
    // Apply keystrokes before rebuilding layout so this frame paints the
    // same source the caret/ranges describe (avoids a one-frame vertical jerk).
    if state.focused {
        // While the `[[` popup is open, arrows/Enter/Tab/Escape drive it.
        handle_suggestion_keys(ui, project, body, state);
        apply_text_input(ui, body, state);
    }
    state.cursor = body.floor_char_boundary(state.cursor);
    state.anchor = state.anchor.map(|anchor| body.floor_char_boundary(anchor));

    // Computed after the edits above so the popup never lags a keystroke.
    let suggestions = if state.focused && selection_range(state).is_none() {
        link_suggestions(project, body, state.cursor, state.suggestion_dismissed)
    } else {
        None
    };
    if link_context(body, state.cursor).map(|context| context.open) != state.suggestion_dismissed {
        state.suggestion_dismissed = None;
    }
    match &suggestions {
        Some(found) => {
            let key = (found.context.open, found.query.clone());
            if state.suggestion_key.as_ref() != Some(&key) {
                state.suggestion_key = Some(key);
                state.suggestion_selected = 0;
            }
            state.suggestion_selected = state.suggestion_selected.min(found.titles.len() - 1);
        }
        None => state.suggestion_key = None,
    }

    let text_inset = TEXT_PAD + if blame.is_some() { GUTTER_WIDTH } else { 0.0 };
    let wrap_width = (ui.available_width() - text_inset - TEXT_PAD).max(0.0);
    let spacing_y = ui.spacing().item_spacing.y;
    let layout = build_layout(body);
    let mut galleys = Vec::with_capacity(layout.blocks.len());
    let mut content_height = spacing_y;
    for block in &layout.blocks {
        let galley = ui
            .fonts_mut(|fonts| fonts.layout_job(layout_job(project, body, block, ui, wrap_width)));
        content_height += galley.size().y + spacing_y;
        galleys.push(galley);
    }

    let desired = egui::vec2(ui.available_width(), content_height.max(120.0));
    let (_, rect) = ui.allocate_space(desired);
    let response = ui.interact(rect, id, Sense::click_and_drag());

    // A link opens on click unless the caret is already inside it, where a
    // click places the caret so the link text can be edited.
    let (was_focused, caret) = (state.focused, state.cursor);
    let link_at = |pos: egui::Pos2| {
        let cursor = cursor_at_pointer(body, &layout, &galleys, rect, pos, spacing_y, text_inset);
        wiki_link_at(body, &layout, cursor)
            .filter(|(range, _)| !(was_focused && range.start < caret && caret < range.end))
    };
    let mut action = UiAction::None;
    let shift = ui.input(|input| input.modifiers.shift);
    // Dragging selects text. The press origin, not the point where the drag
    // was recognised, is where the selection starts.
    if response.drag_started() {
        state.focused = true;
        state.preferred_x = None;
        response.request_focus();
        let origin = ui
            .input(|input| input.pointer.press_origin())
            .or_else(|| response.interact_pointer_pos());
        if let Some(pos) = origin {
            let start =
                cursor_at_pointer(body, &layout, &galleys, rect, pos, spacing_y, text_inset);
            state.anchor = if shift {
                state.anchor.or(Some(state.cursor))
            } else {
                Some(start)
            };
        }
    }
    if response.dragged()
        && let Some(pos) = response.interact_pointer_pos()
    {
        state.cursor = cursor_at_pointer(body, &layout, &galleys, rect, pos, spacing_y, text_inset);
    }
    if response.clicked() {
        let link = response
            .interact_pointer_pos()
            .and_then(link_at)
            .map(|(_, title)| title);
        if let Some(title) = link {
            let floating = ui.input(|input| input.modifiers.command);
            action = open_link(project, parent, &title, floating);
        } else {
            state.focused = true;
            state.preferred_x = None;
            response.request_focus();
            if let Some(pos) = response.interact_pointer_pos() {
                let clicked =
                    cursor_at_pointer(body, &layout, &galleys, rect, pos, spacing_y, text_inset);
                move_caret(state, clicked, shift);
                // Double click selects the word, triple click the line.
                if response.triple_clicked() {
                    state.anchor = Some(line_start(body, clicked));
                    state.cursor = line_end(body, clicked);
                } else if response.double_clicked()
                    && let Some(word) = word_range(body, clicked)
                {
                    state.anchor = Some(word.start);
                    state.cursor = word.end;
                }
            }
        }
    } else if response.lost_focus() {
        state.focused = false;
        state.preferred_x = None;
    }
    if response
        .hover_pos()
        .is_some_and(|pos| link_at(pos).is_some())
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if state.focused {
        apply_vertical_navigation(ui, body, state, &layout, &galleys, spacing_y);
        // Keep arrow keys on the caret instead of moving egui focus elsewhere.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    // Tab and Escape belong to the suggestion popup while it is open.
                    tab: suggestions.is_some(),
                    escape: suggestions.is_some(),
                },
            );
        });
    }

    let line_authors = blame
        .as_ref()
        .map(|blame| assign_lines(blame.saved_body, blame.spans, body, blame.local));
    let painter = ui.painter_at(rect);
    let mut caret_bottom = None;
    let mut cursor_y = rect.top() + spacing_y;
    // A cursor on a line boundary belongs to exactly one block (the later one),
    // otherwise it would be drawn at the end of one line and the start of the next.
    let caret_block = state
        .focused
        .then(|| block_index_for_cursor(&layout, state.cursor))
        .flatten();
    let selection = state.focused.then(|| selection_range(state)).flatten();
    let mut caret_rect = None;
    for (index, (block, galley)) in layout.blocks.iter().zip(&galleys).enumerate() {
        let pos = egui::pos2(rect.left() + text_inset, cursor_y);
        if let Some(authors) = &line_authors {
            paint_blame_gutter(
                ui,
                body,
                block,
                authors,
                rect.left(),
                cursor_y,
                galley.size().y,
            );
        }
        if let Some(selection) = &selection {
            for highlight in selection_rects(body, block, galley, selection) {
                painter.rect_filled(
                    highlight.translate(pos.to_vec2()),
                    0.0,
                    ui.visuals().selection.bg_fill,
                );
            }
        }
        painter.galley(pos, galley.clone(), ui.visuals().text_color());

        if caret_block == Some(index) {
            let local = state.cursor.saturating_sub(block.range.start);
            let caret = galley.pos_from_cursor(egui::text::CCursor {
                index: byte_to_char_index(&body[block.range.clone()], local),
                prefer_next_row: false,
            });
            let x = pos.x + caret.min.x;
            let y = pos.y + caret.min.y;
            painter.vline(
                x,
                y..=(y + caret.height()),
                egui::Stroke::new(1.0_f32, ui.visuals().text_color()),
            );
            caret_bottom = Some(egui::pos2(x, y + caret.height()));
            caret_rect = Some(egui::Rect::from_min_size(
                egui::pos2(x, y),
                egui::vec2(1.0, caret.height()),
            ));
        }

        cursor_y += galley.size().y + spacing_y;
    }

    // Keep the caret visible when it moved, whether by key or by dragging
    // past the edge of the view.
    if let Some(caret_rect) = caret_rect
        && (state.cursor != cursor_before || response.dragged())
    {
        ui.scroll_to_rect(caret_rect, None);
    }

    if let (Some(found), Some(anchor)) = (&suggestions, caret_bottom) {
        let picked = suggestion_popup(ui, &found.titles, state.suggestion_selected, anchor);
        if let Some(index) = picked {
            accept_suggestion(body, state, &found.context, &found.titles[index]);
            // The press that picked a row may have taken focus from the surface.
            state.focused = true;
            response.request_focus();
            ui.ctx().request_repaint();
        }
    }

    action
}

/// Where a `[[` link is being typed: the caret sits inside its title text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkContext {
    /// Byte offset of the opening `[[`.
    open: usize,
    /// Byte offset where the title text starts.
    query_start: usize,
    /// End of the text an accepted suggestion replaces, including a `]]`
    /// that is already there.
    replace_end: usize,
}

/// Find the unfinished `[[` link around `cursor`, if any. Links never span lines.
fn link_context(body: &str, cursor: usize) -> Option<LinkContext> {
    if cursor > body.len() || !body.is_char_boundary(cursor) {
        return None;
    }
    let line_start = body[..cursor].rfind('\n').map_or(0, |index| index + 1);
    let before = &body[line_start..cursor];
    let open = before.rfind("[[")?;
    if before[open + 2..].contains(['[', ']']) {
        return None;
    }
    let after = &body[cursor..];
    let after = &after[..after.find('\n').unwrap_or(after.len())];
    let replace_end = match after.find("]]") {
        Some(close) if !after[..close].contains('[') => cursor + close + 2,
        _ => cursor,
    };
    Some(LinkContext {
        open: line_start + open,
        query_start: line_start + open + 2,
        replace_end,
    })
}

/// Pages that match the text typed after `[[`.
struct LinkSuggestions {
    context: LinkContext,
    query: String,
    titles: Vec<String>,
}

fn link_suggestions(
    project: &Project,
    body: &str,
    cursor: usize,
    dismissed: Option<usize>,
) -> Option<LinkSuggestions> {
    let context = link_context(body, cursor)?;
    if dismissed == Some(context.open) {
        return None;
    }
    let query = &body[context.query_start..cursor];
    let titles: Vec<String> = suggest_link_titles(
        project
            .pages()
            .iter()
            .map(|page| page.frontmatter.title.as_str())
            .filter(|title| !title.trim().is_empty()),
        query,
        MAX_SUGGESTIONS,
    )
    .into_iter()
    .map(str::to_owned)
    .collect();
    if titles.is_empty() {
        return None;
    }
    // Nothing left to complete once a closed link already names the page.
    let closed = context.replace_end > cursor;
    if closed
        && titles.len() == 1
        && body[context.query_start..context.replace_end - 2] == titles[0]
    {
        return None;
    }
    Some(LinkSuggestions {
        context,
        query: query.to_owned(),
        titles,
    })
}

/// Swap the typed text for `title`, close the link, and put the caret after it.
fn accept_suggestion(
    body: &mut String,
    state: &mut LiveMarkdownState,
    context: &LinkContext,
    title: &str,
) {
    let replacement = format!("{title}]]");
    body.replace_range(context.query_start..context.replace_end, &replacement);
    state.cursor = context.query_start + replacement.len();
    state.anchor = None;
    state.preferred_x = None;
    state.suggestion_key = None;
}

/// Consume the keys that drive the popup so they do not also edit the text.
fn handle_suggestion_keys(
    ui: &egui::Ui,
    project: &Project,
    body: &mut String,
    state: &mut LiveMarkdownState,
) {
    // Shift-arrows and selections belong to the editor, not the popup.
    if selection_range(state).is_some() || ui.input(|input| input.modifiers.shift) {
        return;
    }
    let Some(found) = link_suggestions(project, body, state.cursor, state.suggestion_dismissed)
    else {
        return;
    };
    let none = egui::Modifiers::NONE;
    let (up, down, enter, tab, escape) = ui.input_mut(|input| {
        (
            input.consume_key(none, egui::Key::ArrowUp),
            input.consume_key(none, egui::Key::ArrowDown),
            input.consume_key(none, egui::Key::Enter),
            input.consume_key(none, egui::Key::Tab),
            input.consume_key(none, egui::Key::Escape),
        )
    });
    let count = found.titles.len();
    let selected = state.suggestion_selected.min(count - 1);
    if up {
        state.suggestion_selected = (selected + count - 1) % count;
    } else if down {
        state.suggestion_selected = (selected + 1) % count;
    }
    if enter || tab {
        accept_suggestion(body, state, &found.context, &found.titles[selected]);
    } else if escape {
        state.suggestion_dismissed = Some(found.context.open);
    }
}

/// Floating list under the caret. Returns the row pressed with the mouse.
///
/// Rows react on press, not release: the press takes focus from the editor,
/// and by release the popup would already be gone.
fn suggestion_popup(
    ui: &egui::Ui,
    titles: &[String],
    selected: usize,
    anchor: egui::Pos2,
) -> Option<usize> {
    let mut picked = None;
    egui::Area::new(egui::Id::new("wiki_link_suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor + egui::vec2(0.0, 2.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(180.0);
                for (index, title) in titles.iter().enumerate() {
                    let row = ui.selectable_label(index == selected, title);
                    if row.hovered() && ui.input(|input| input.pointer.primary_pressed()) {
                        picked = Some(index);
                    }
                }
            });
        });
    picked
}

/// The link to open for `title`: the page if it exists, otherwise a new note.
fn open_link(project: &Project, parent: &Path, title: &str, floating: bool) -> UiAction {
    match project.resolve_title(title) {
        Some(id) if floating => UiAction::OpenFloating(id),
        Some(id) => UiAction::OpenPage(id),
        None => UiAction::SubmitCreatePage {
            parent: parent.to_path_buf(),
            template: TemplateKind::Note,
            title: title.to_owned(),
            linked_nation: None,
        },
    }
}

/// The text between the brackets of a `[[Title]]` run.
fn wiki_title(run_text: &str) -> &str {
    run_text
        .strip_prefix("[[")
        .and_then(|text| text.strip_suffix("]]"))
        .unwrap_or(run_text)
        .trim()
}

/// The wiki link run containing `cursor`, with its title.
fn wiki_link_at(
    source: &str,
    layout: &DocumentLayout,
    cursor: usize,
) -> Option<(SourceRange, String)> {
    let block = &layout.blocks[block_index_for_cursor(layout, cursor)?];
    let run = block.runs.iter().find(|run| {
        run.kind == RunKind::WikiLink && run.range.start <= cursor && cursor < run.range.end
    })?;
    let title = wiki_title(&source[run.range.clone()]);
    (!title.is_empty()).then(|| (run.range.clone(), title.to_owned()))
}

/// Split `source` into blocks and inline runs with byte offsets.
pub(crate) fn build_layout(source: &str) -> DocumentLayout {
    let mut blocks = Vec::new();
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let len = line.len();
        let range = offset..offset + len;
        let trimmed_end = line.trim_end_matches(['\r', '\n']);
        let block = if trimmed_end.is_empty() {
            Block {
                range: range.clone(),
                kind: BlockKind::Empty,
                runs: Vec::new(),
            }
        } else if let Some(heading) = parse_heading(trimmed_end) {
            let marker_len = heading.level as usize + 1;
            let text_start = range.start + marker_len.min(trimmed_end.len());
            let text_end = range.start + trimmed_end.len();
            let mut runs = Vec::new();
            if text_start > range.start {
                runs.push(TextRun {
                    range: range.start..text_start,
                    kind: RunKind::Plain,
                });
            }
            runs.extend(inline_runs(source, text_start..text_end));
            Block {
                range: range.clone(),
                kind: BlockKind::Heading(heading.level),
                runs,
            }
        } else {
            let text_end = range.start + trimmed_end.len();
            Block {
                range: range.clone(),
                kind: BlockKind::Paragraph,
                runs: inline_runs(source, range.start..text_end),
            }
        };
        blocks.push(block);
        offset += len;
    }
    // An empty document, or one ending in a newline, has a final empty line
    // where the caret can sit.
    if source.is_empty() || source.ends_with('\n') {
        blocks.push(Block {
            range: source.len()..source.len(),
            kind: BlockKind::Empty,
            runs: Vec::new(),
        });
    }
    DocumentLayout { blocks }
}

struct HeadingLine {
    level: u8,
}

fn parse_heading(line: &str) -> Option<HeadingLine> {
    let bytes = line.as_bytes();
    let mut level = 0u8;
    while (level as usize) < bytes.len() && bytes[level as usize] == b'#' && level < 6 {
        level += 1;
    }
    if level == 0 || bytes.get(level as usize) != Some(&b' ') {
        return None;
    }
    Some(HeadingLine { level })
}

fn inline_runs(source: &str, range: SourceRange) -> Vec<TextRun> {
    let slice = &source[range.clone()];
    let base = range.start;
    let mut runs = Vec::new();
    let mut i = 0usize;
    while i < slice.len() {
        if let Some(run) = match_wiki(slice, i)
            .or_else(|| match_wrapped(slice, i, '`', RunKind::Code))
            .or_else(|| match_wrapped(slice, i, '*', RunKind::Emphasis))
        {
            if run.0 > i {
                runs.push(TextRun {
                    range: base + i..base + run.0,
                    kind: RunKind::Plain,
                });
            }
            runs.push(TextRun {
                range: base + run.0..base + run.1,
                kind: run.2,
            });
            i = run.1;
            continue;
        }
        // Start after the current character: when a marker such as an unclosed
        // `[[` fails to match, it is still text and must be drawn as plain.
        let after = i + slice[i..].chars().next().map_or(1, char::len_utf8);
        let next = next_special(slice, after).unwrap_or(slice.len());
        if next > i {
            runs.push(TextRun {
                range: base + i..base + next,
                kind: RunKind::Plain,
            });
        }
        i = next;
    }
    if runs.is_empty() && !range.is_empty() {
        runs.push(TextRun {
            range,
            kind: RunKind::Plain,
        });
    }
    runs
}

fn match_wiki(slice: &str, start: usize) -> Option<(usize, usize, RunKind)> {
    if !slice[start..].starts_with("[[") {
        return None;
    }
    let rest = &slice[start + 2..];
    let end = rest.find("]]")?;
    Some((start, start + 2 + end + 2, RunKind::WikiLink))
}

fn match_wrapped(
    slice: &str,
    start: usize,
    marker: char,
    kind: RunKind,
) -> Option<(usize, usize, RunKind)> {
    let bytes = slice.as_bytes();
    if bytes.get(start).copied() != Some(marker as u8) {
        return None;
    }
    // Prefer **strong** over single *
    if marker == '*' && bytes.get(start + 1).copied() == Some(b'*') {
        let rest = &slice[start + 2..];
        let end = rest.find("**")?;
        return Some((start, start + 2 + end + 2, RunKind::Strong));
    }
    let rest = &slice[start + 1..];
    let end = rest.find(marker)?;
    if end == 0 {
        return None;
    }
    Some((start, start + 1 + end + 1, kind))
}

fn next_special(slice: &str, start: usize) -> Option<usize> {
    slice[start..]
        .char_indices()
        .find(|(_, ch)| matches!(ch, '[' | '`' | '*'))
        .map(|(idx, _)| start + idx)
}

fn layout_job(
    project: &Project,
    source: &str,
    block: &Block,
    ui: &egui::Ui,
    wrap_width: f32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    if matches!(block.kind, BlockKind::Empty) {
        job.append(
            " ",
            0.0,
            TextFormat {
                font_id: font_id(ui, block.kind),
                color: ui.visuals().text_color(),
                ..Default::default()
            },
        );
        return job;
    }
    if block.runs.is_empty() {
        job.append(
            &source[block.range.clone()],
            0.0,
            TextFormat {
                font_id: font_id(ui, block.kind),
                color: ui.visuals().text_color(),
                ..Default::default()
            },
        );
        return job;
    }
    for run in &block.runs {
        let text = &source[run.range.clone()];
        let mut format = format_for(ui, block.kind, run.kind);
        if run.kind == RunKind::WikiLink {
            // Links to pages that do not exist yet stand out.
            if project.resolve_title(wiki_title(text)).is_none() {
                format.color = ui.visuals().warn_fg_color;
            }
            format.underline = egui::Stroke::new(1.0, format.color);
        }
        job.append(text, 0.0, format);
    }
    job
}

fn font_id(ui: &egui::Ui, kind: BlockKind) -> FontId {
    match kind {
        BlockKind::Heading(1) => FontId::new(28.0, FontFamily::Proportional),
        BlockKind::Heading(2) => FontId::new(24.0, FontFamily::Proportional),
        BlockKind::Heading(_) => FontId::new(20.0, FontFamily::Proportional),
        BlockKind::Paragraph | BlockKind::Empty => TextStyle::Body.resolve(ui.style()),
    }
}

fn format_for(ui: &egui::Ui, block: BlockKind, run: RunKind) -> TextFormat {
    let mut format = TextFormat {
        font_id: font_id(ui, block),
        color: ui.visuals().text_color(),
        ..Default::default()
    };
    match run {
        RunKind::Plain => {}
        RunKind::Emphasis => format.italics = true,
        RunKind::Strong => format.color = ui.visuals().strong_text_color(),
        RunKind::Code => {
            format.font_id = TextStyle::Monospace.resolve(ui.style());
            format.background = ui.visuals().code_bg_color;
        }
        RunKind::WikiLink => format.color = ui.visuals().hyperlink_color,
    }
    format
}

fn paint_blame_gutter(
    ui: &egui::Ui,
    body: &str,
    block: &Block,
    authors: &[Option<Author>],
    left: f32,
    top: f32,
    height: f32,
) {
    let start = line_index_at(body, block.range.start);
    let end = if block.range.end > block.range.start {
        line_index_at(body, block.range.end - 1).max(start)
    } else {
        start
    };
    let count = end - start + 1;
    let pointer = ui.input(|input| input.pointer.hover_pos());
    for offset in 0..count {
        let Some(author) = authors.get(start + offset).and_then(Option::as_ref) else {
            continue;
        };
        let [red, green, blue] = author.rgb();
        let y0 = top + height * offset as f32 / count as f32;
        let y1 = top + height * (offset + 1) as f32 / count as f32;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(egui::pos2(left, y0), egui::pos2(left + 4.0, y1)),
            0.0,
            egui::Color32::from_rgb(red, green, blue),
        );
        let hover = egui::Rect::from_min_max(
            egui::pos2(left, y0),
            egui::pos2(left + GUTTER_WIDTH, y1),
        );
        if pointer.is_some_and(|pos| hover.contains(pos)) {
            show_author_tip(ui, &author.name);
        }
    }
}

fn show_author_tip(ui: &egui::Ui, name: &str) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text_width = ui
        .painter()
        .layout_no_wrap(name.to_owned(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x;
    // The popup frame eats into the text width. Size the window to the name
    // so an unbroken name stays on one line instead of wrapping mid-word.
    let chrome = ui.spacing().menu_margin.sum().x + ui.visuals().window_stroke().width * 2.0;
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        egui::Id::new(("blame_author_tip", name)),
        egui::PopupAnchor::Pointer,
    )
    .gap(12.0)
    .width(text_width + chrome + 2.0)
    .show(|ui| {
        ui.set_min_width(text_width);
        ui.add(egui::Label::new(name).extend());
    });
}

fn cursor_at_pointer(
    source: &str,
    layout: &DocumentLayout,
    galleys: &[Arc<Galley>],
    rect: egui::Rect,
    pos: egui::Pos2,
    spacing_y: f32,
    text_inset: f32,
) -> usize {
    let mut cursor_y = rect.top() + spacing_y;
    for (index, (block, galley)) in layout.blocks.iter().zip(galleys).enumerate() {
        let height = galley.size().y + spacing_y;
        let is_last = index + 1 == layout.blocks.len();
        if pos.y <= cursor_y + height || is_last {
            let local = egui::vec2(pos.x - rect.left() - text_inset, pos.y - cursor_y);
            let cursor = galley.cursor_from_pos(local);
            let byte = char_to_byte_index(&source[block.range.clone()], cursor.index);
            return (block.range.start + byte).min(content_end(source, block));
        }
        cursor_y += height;
    }
    source.len()
}

/// Selected source bytes, if the caret and anchor differ.
fn selection_range(state: &LiveMarkdownState) -> Option<SourceRange> {
    let anchor = state.anchor?;
    (anchor != state.cursor).then(|| anchor.min(state.cursor)..anchor.max(state.cursor))
}

/// Remove the selected text. Returns false when nothing was selected.
fn delete_selection(body: &mut String, state: &mut LiveMarkdownState) -> bool {
    let Some(range) = selection_range(state) else {
        state.anchor = None;
        return false;
    };
    body.replace_range(range.clone(), "");
    state.cursor = range.start;
    state.anchor = None;
    true
}

/// Type `text` over the selection, or at the caret when nothing is selected.
fn replace_selection(body: &mut String, state: &mut LiveMarkdownState, text: &str) {
    delete_selection(body, state);
    body.insert_str(state.cursor, text);
    state.cursor += text.len();
}

/// Move the caret to `target`, extending the selection when `extend` is set.
fn move_caret(state: &mut LiveMarkdownState, target: usize, extend: bool) {
    if extend {
        state.anchor.get_or_insert(state.cursor);
    } else {
        state.anchor = None;
    }
    state.cursor = target;
}

fn line_start(body: &str, index: usize) -> usize {
    body[..index].rfind('\n').map_or(0, |at| at + 1)
}

fn line_end(body: &str, index: usize) -> usize {
    body[index..].find('\n').map_or(body.len(), |at| index + at)
}

/// Bytes of the word around `index`, if it sits on one.
fn word_range(body: &str, index: usize) -> Option<SourceRange> {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let start = body[..index]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_word(*ch))
        .last()
        .map_or(index, |(at, _)| at);
    let end = body[index..]
        .char_indices()
        .find(|(_, ch)| !is_word(*ch))
        .map_or(body.len(), |(at, _)| index + at);
    (start < end).then_some(start..end)
}

#[derive(PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Other,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() && ch != '\n' {
        CharClass::Space
    } else {
        CharClass::Other
    }
}

/// Start of the word before `index` (Ctrl+Left). Skips spaces, then one run of
/// word characters or of punctuation. A line break counts as a stop of its own.
fn prev_word_boundary(body: &str, index: usize) -> usize {
    let mut chars = body[..index].char_indices().rev().peekable();
    let mut pos = index;
    while let Some(&(at, ch)) = chars.peek() {
        if char_class(ch) != CharClass::Space {
            break;
        }
        pos = at;
        chars.next();
    }
    match chars.peek() {
        None => 0,
        Some(&(at, '\n')) => {
            if pos == index {
                at
            } else {
                pos
            }
        }
        Some(&(_, first)) => {
            let class = char_class(first);
            for (at, ch) in chars {
                if char_class(ch) != class {
                    break;
                }
                pos = at;
            }
            pos
        }
    }
}

/// End of the word after `index` (Ctrl+Right); the mirror of `prev_word_boundary`.
fn next_word_boundary(body: &str, index: usize) -> usize {
    let mut chars = body[index..].char_indices().peekable();
    let mut pos = index;
    while let Some(&(at, ch)) = chars.peek() {
        if char_class(ch) != CharClass::Space {
            break;
        }
        pos = index + at + ch.len_utf8();
        chars.next();
    }
    match chars.peek() {
        None => body.len(),
        Some(&(at, '\n')) => {
            if pos == index {
                index + at + 1
            } else {
                pos
            }
        }
        Some(&(_, first)) => {
            let class = char_class(first);
            for (at, ch) in chars {
                if char_class(ch) != class {
                    break;
                }
                pos = index + at + ch.len_utf8();
            }
            pos
        }
    }
}

fn apply_text_input(ui: &egui::Ui, body: &mut String, state: &mut LiveMarkdownState) {
    let mut to_copy = None;
    ui.input(|input| {
        for event in &input.events {
            match event {
                egui::Event::Text(text) => {
                    state.preferred_x = None;
                    replace_selection(body, state, text);
                }
                egui::Event::Paste(text) => {
                    state.preferred_x = None;
                    replace_selection(body, state, &text.replace("\r\n", "\n"));
                }
                egui::Event::Copy => {
                    if let Some(range) = selection_range(state) {
                        to_copy = Some(body[range].to_owned());
                    }
                }
                egui::Event::Cut => {
                    if let Some(range) = selection_range(state) {
                        to_copy = Some(body[range].to_owned());
                        state.preferred_x = None;
                        delete_selection(body, state);
                    }
                }
                egui::Event::Key {
                    key: egui::Key::A,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.command && !modifiers.shift && !modifiers.alt => {
                    state.preferred_x = None;
                    state.anchor = Some(0);
                    state.cursor = body.len();
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    state.preferred_x = None;
                    if !delete_selection(body, state) && state.cursor > 0 {
                        let start = if modifiers.command {
                            prev_word_boundary(body, state.cursor)
                        } else {
                            prev_char_boundary(body, state.cursor)
                        };
                        body.replace_range(start..state.cursor, "");
                        state.cursor = start;
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Delete,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    state.preferred_x = None;
                    if !delete_selection(body, state) && state.cursor < body.len() {
                        let end = if modifiers.command {
                            next_word_boundary(body, state.cursor)
                        } else {
                            next_char_boundary(body, state.cursor)
                        };
                        body.replace_range(state.cursor..end, "");
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } => {
                    state.preferred_x = None;
                    replace_selection(body, state, "\n");
                }
                egui::Event::Key {
                    key: egui::Key::ArrowLeft,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.alt => {
                    state.preferred_x = None;
                    let target = match selection_range(state) {
                        _ if modifiers.command => prev_word_boundary(body, state.cursor),
                        Some(range) if !modifiers.shift => range.start,
                        _ => prev_char_boundary(body, state.cursor),
                    };
                    move_caret(state, target, modifiers.shift);
                }
                egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.alt => {
                    state.preferred_x = None;
                    let target = match selection_range(state) {
                        _ if modifiers.command => next_word_boundary(body, state.cursor),
                        Some(range) if !modifiers.shift => range.end,
                        _ => next_char_boundary(body, state.cursor),
                    };
                    move_caret(state, target, modifiers.shift);
                }
                egui::Event::Key {
                    key: egui::Key::Home,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.alt => {
                    state.preferred_x = None;
                    let target = if modifiers.command {
                        0
                    } else {
                        line_start(body, state.cursor)
                    };
                    move_caret(state, target, modifiers.shift);
                }
                egui::Event::Key {
                    key: egui::Key::End,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.alt => {
                    state.preferred_x = None;
                    let target = if modifiers.command {
                        body.len()
                    } else {
                        line_end(body, state.cursor)
                    };
                    move_caret(state, target, modifiers.shift);
                }
                _ => {}
            }
        }
    });
    if let Some(text) = to_copy {
        ui.ctx().copy_text(text);
    }
}

fn apply_vertical_navigation(
    ui: &egui::Ui,
    body: &str,
    state: &mut LiveMarkdownState,
    layout: &DocumentLayout,
    galleys: &[Arc<Galley>],
    spacing_y: f32,
) {
    // (direction, extend selection) per key press, in order.
    let moves: Vec<(i32, bool)> = ui.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.command && !modifiers.alt => match key {
                    egui::Key::ArrowUp => Some((-1, modifiers.shift)),
                    egui::Key::ArrowDown => Some((1, modifiers.shift)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    });
    for (direction, extend) in moves {
        if extend {
            state.anchor.get_or_insert(state.cursor);
        } else {
            state.anchor = None;
        }
        move_cursor_vertically(body, state, layout, galleys, spacing_y, direction);
    }
}

fn move_cursor_vertically(
    body: &str,
    state: &mut LiveMarkdownState,
    layout: &DocumentLayout,
    galleys: &[Arc<Galley>],
    spacing_y: f32,
    direction: i32,
) {
    let Some(block_index) = block_index_for_cursor(layout, state.cursor) else {
        return;
    };
    let block = &layout.blocks[block_index];
    let galley = &galleys[block_index];
    let local_byte = state.cursor.saturating_sub(block.range.start);
    let char_index =
        byte_to_char_index(&body[block.range.clone()], local_byte).min(galley.end().index);
    let ccursor = egui::text::CCursor {
        index: char_index,
        prefer_next_row: false,
    };
    let caret = galley.pos_from_cursor(ccursor);
    let h_pos = state.preferred_x.unwrap_or_else(|| caret.center().x);
    state.preferred_x = Some(h_pos);

    let row_height = caret.height().max(1.0);
    let mut block_top = spacing_y;
    for galley in galleys.iter().take(block_index) {
        block_top += galley.size().y + spacing_y;
    }
    let target = egui::pos2(
        h_pos,
        block_top + caret.center().y + direction as f32 * row_height,
    );
    state.cursor = cursor_at_content_pos(body, layout, galleys, target, spacing_y);
}

/// Highlight rectangles, in galley coordinates, for the part of `selection`
/// that falls inside `block`. A selected line break adds a small stub at the
/// end of the line so empty lines and line ends show as selected.
fn selection_rects(
    source: &str,
    block: &Block,
    galley: &Galley,
    selection: &SourceRange,
) -> Vec<egui::Rect> {
    if selection.start >= block.range.end || selection.end <= block.range.start {
        return Vec::new();
    }
    let end = content_end(source, block);
    let text = &source[block.range.start..end];
    let (from, to, with_break) = if block.kind == BlockKind::Empty {
        // The galley of an empty line holds one space for the caret to sit on.
        (0, 1, true)
    } else {
        let start = selection.start.clamp(block.range.start, end) - block.range.start;
        let stop = selection.end.clamp(block.range.start, end) - block.range.start;
        (
            byte_to_char_index(text, start),
            byte_to_char_index(text, stop),
            selection.end > end && block.range.end > end,
        )
    };
    let x_at = |index: usize, prefer_next_row: bool| {
        galley
            .pos_from_cursor(egui::text::CCursor {
                index,
                prefer_next_row,
            })
            .min
            .x
    };
    let mut rects = Vec::new();
    let mut row_start = 0usize;
    for placed in &galley.rows {
        let row_end = row_start + placed.char_count_excluding_newline();
        let (a, b) = (from.max(row_start), to.min(row_end));
        let rect = placed.rect();
        if a < b {
            rects.push(egui::Rect::from_x_y_ranges(
                x_at(a, true)..=x_at(b, false),
                rect.y_range(),
            ));
        }
        row_start = row_end;
    }
    if with_break && let Some(last) = galley.rows.last() {
        let x = x_at(row_start, false);
        rects.push(egui::Rect::from_x_y_ranges(
            x..=x + 4.0,
            last.rect().y_range(),
        ));
    }
    rects
}

fn block_index_for_cursor(layout: &DocumentLayout, cursor: usize) -> Option<usize> {
    for (index, block) in layout.blocks.iter().enumerate() {
        let last = index + 1 == layout.blocks.len();
        if cursor >= block.range.start
            && (cursor < block.range.end || (last && cursor <= block.range.end))
        {
            return Some(index);
        }
    }
    layout.blocks.len().checked_sub(1)
}

fn cursor_at_content_pos(
    source: &str,
    layout: &DocumentLayout,
    galleys: &[Arc<Galley>],
    pos: egui::Pos2,
    spacing_y: f32,
) -> usize {
    let mut cursor_y = spacing_y;
    for (index, (block, galley)) in layout.blocks.iter().zip(galleys).enumerate() {
        let height = galley.size().y + spacing_y;
        let is_last = index + 1 == layout.blocks.len();
        if pos.y <= cursor_y + height || is_last {
            let local = egui::vec2(pos.x, (pos.y - cursor_y).max(0.0));
            let cursor = galley.cursor_from_pos(local);
            let byte = char_to_byte_index(&source[block.range.clone()], cursor.index);
            return (block.range.start + byte).min(content_end(source, block));
        }
        cursor_y += height;
    }
    source.len()
}

/// End of a block's text, before its trailing line break.
///
/// Clicks and vertical moves clamp here so they never land on the next line's start.
fn content_end(source: &str, block: &Block) -> usize {
    block.range.start
        + source[block.range.clone()]
            .trim_end_matches(['\r', '\n'])
            .len()
}

fn prev_char_boundary(text: &str, index: usize) -> usize {
    if index == 0 {
        return 0;
    }
    let mut i = index - 1;
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(text: &str, index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    let mut i = index + 1;
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn byte_to_char_index(slice: &str, byte: usize) -> usize {
    let byte = byte.min(slice.len());
    slice[..byte].chars().count()
}

fn char_to_byte_index(slice: &str, chars: usize) -> usize {
    slice
        .char_indices()
        .nth(chars)
        .map(|(idx, _)| idx)
        .unwrap_or(slice.len())
}

#[cfg(test)]
mod tests {
    use super::{
        BlockKind, LiveMarkdownState, RunKind, block_index_for_cursor, build_layout,
        delete_selection, line_end, line_start, link_context, move_caret, next_word_boundary,
        prev_word_boundary, replace_selection, selection_range, wiki_link_at, word_range,
    };

    struct Harness {
        ctx: egui::Context,
        project: crate::backend::Project,
        body: String,
        state: LiveMarkdownState,
        /// A header field drawn above the surface, like the page title.
        title: Option<String>,
        grab_focus: bool,
    }

    impl Harness {
        fn new(body: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("mot-live-{}", uuid::Uuid::new_v4()));
            Self {
                ctx: egui::Context::default(),
                project: crate::backend::Project::create(
                    &dir,
                    "Test",
                    None,
                    crate::backend::test_author(),
                )
                .expect("project"),
                body: body.to_owned(),
                state: LiveMarkdownState {
                    cursor: body.len(),
                    focused: true,
                    ..Default::default()
                },
                title: None,
                grab_focus: true,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                events,
                ..Default::default()
            };
            let grab_focus = std::mem::take(&mut self.grab_focus);
            let _ = self.ctx.run_ui(input, |ui| {
                if let Some(title) = &mut self.title {
                    ui.add(egui::TextEdit::singleline(title).id(egui::Id::new("title")));
                }
                if grab_focus {
                    ui.memory_mut(|memory| memory.request_focus(super::surface_id(ui)));
                }
                super::show(
                    ui,
                    &self.project,
                    std::path::Path::new(""),
                    &mut self.body,
                    &mut self.state,
                    None,
                );
            });
        }

        fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
        }
    }

    #[test]
    fn shift_arrows_select_and_edits_replace_the_selection() {
        let mut live = Harness::new("hello world");
        live.frame(vec![]);
        for _ in 0..5 {
            live.key(egui::Key::ArrowLeft, egui::Modifiers::SHIFT);
        }
        assert_eq!(selection_range(&live.state), Some(6..11));
        live.key(egui::Key::Backspace, egui::Modifiers::NONE);
        assert_eq!((live.body.as_str(), live.state.cursor), ("hello ", 6));

        live.key(egui::Key::A, egui::Modifiers::COMMAND);
        assert_eq!(selection_range(&live.state), Some(0..6));
        live.frame(vec![egui::Event::Text("x".to_owned())]);
        assert_eq!(live.body, "x");

        live.frame(vec![egui::Event::Paste("one\r\ntwo".to_owned())]);
        assert_eq!(live.body, "xone\ntwo");
        // Shift+Up from the second line selects back into the first.
        live.key(egui::Key::ArrowUp, egui::Modifiers::SHIFT);
        assert!(selection_range(&live.state).is_some());
        // A plain arrow collapses the selection at its edge.
        live.key(egui::Key::ArrowLeft, egui::Modifiers::NONE);
        assert_eq!(selection_range(&live.state), None);
    }

    #[test]
    fn typing_in_a_header_field_does_not_edit_the_body() {
        let mut live = Harness::new("body");
        live.title = Some(String::new());
        live.frame(vec![]);
        live.frame(vec![egui::Event::Text("a".to_owned())]);
        assert_eq!(live.body, "bodya");

        // Focus moves to the title field, as when it is clicked.
        live.ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::new("title")));
        live.frame(vec![]);
        live.frame(vec![egui::Event::Text("T".to_owned())]);
        live.key(egui::Key::Backspace, egui::Modifiers::NONE);
        live.frame(vec![egui::Event::Text("Title".to_owned())]);
        assert_eq!(live.body, "bodya");
        assert_eq!(live.title.as_deref(), Some("Title"));
        assert!(!live.state.focused);
    }

    #[test]
    fn ctrl_moves_and_selects_by_word() {
        let mut live = Harness::new("alpha beta gamma");
        live.frame(vec![]);
        live.key(egui::Key::ArrowLeft, egui::Modifiers::COMMAND);
        assert_eq!(
            (live.state.cursor, selection_range(&live.state)),
            (11, None)
        );
        live.key(
            egui::Key::ArrowLeft,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        );
        live.key(
            egui::Key::ArrowLeft,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        );
        assert_eq!(selection_range(&live.state), Some(0..11));
        live.key(
            egui::Key::ArrowRight,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        );
        assert_eq!(selection_range(&live.state), Some(5..11));
        // Ctrl+Backspace deletes a word; with a selection it deletes just that.
        live.key(egui::Key::Backspace, egui::Modifiers::COMMAND);
        assert_eq!(live.body, "alphagamma");
        live.key(egui::Key::Backspace, egui::Modifiers::COMMAND);
        assert_eq!(live.body, "gamma");
        live.state.cursor = 0;
        live.key(egui::Key::Delete, egui::Modifiers::COMMAND);
        assert_eq!(live.body, "");
    }

    #[test]
    fn dragging_the_mouse_selects_text() {
        let mut live = Harness::new("hello world");
        live.state.focused = false;
        live.frame(vec![]);
        let at = |x: f32| egui::pos2(x, 14.0);
        live.frame(vec![
            egui::Event::PointerMoved(at(10.0)),
            egui::Event::PointerButton {
                pos: at(10.0),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for x in [40.0, 90.0, 400.0] {
            live.frame(vec![egui::Event::PointerMoved(at(x))]);
        }
        live.frame(vec![egui::Event::PointerButton {
            pos: at(400.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let selection = selection_range(&live.state).expect("drag selects");
        assert_eq!(
            selection.end, 11,
            "dragging past the end selects to the end"
        );
        assert!(selection.start < 3, "{selection:?}");
        // Typing over a mouse selection replaces it.
        live.frame(vec![egui::Event::Text("Z".to_owned())]);
        assert_eq!(live.body, format!("{}Z", &"hello world"[..selection.start]));
    }

    fn selected(cursor: usize, anchor: usize) -> LiveMarkdownState {
        LiveMarkdownState {
            cursor,
            anchor: Some(anchor),
            ..Default::default()
        }
    }

    #[test]
    fn typing_and_deleting_replace_the_selection() {
        // Backwards selection (caret before anchor) covers "lo wo".
        let mut body = String::from("hello world");
        let mut state = selected(3, 8);
        assert_eq!(selection_range(&state), Some(3..8));
        replace_selection(&mut body, &mut state, "p");
        assert_eq!(
            (body.as_str(), state.cursor, state.anchor),
            ("helprld", 4, None)
        );

        let mut body = String::from("a\nbc\nd");
        let mut state = selected(1, 5);
        assert!(delete_selection(&mut body, &mut state));
        assert_eq!((body.as_str(), state.cursor), ("ad", 1));
        // An empty selection deletes nothing.
        assert!(!delete_selection(&mut body, &mut selected(1, 1)));
    }

    #[test]
    fn shift_moves_extend_and_plain_moves_collapse() {
        let mut state = LiveMarkdownState::default();
        move_caret(&mut state, 3, true);
        move_caret(&mut state, 5, true);
        assert_eq!(selection_range(&state), Some(0..5));
        move_caret(&mut state, 2, false);
        assert_eq!(selection_range(&state), None);
    }

    #[test]
    fn word_jumps_stop_at_word_edges_punctuation_and_line_breaks() {
        let body = "foo  bar, ünï\n  baz";
        // Forward: end of each word, punctuation as its own stop.
        let mut stops = vec![0];
        while *stops.last().unwrap() < body.len() {
            stops.push(next_word_boundary(body, *stops.last().unwrap()));
        }
        let text: Vec<&str> = stops.windows(2).map(|w| &body[w[0]..w[1]]).collect();
        assert_eq!(text, ["foo", "  bar", ",", " ünï", "\n", "  baz"]);
        // Backward is the mirror image.
        let mut stops = vec![body.len()];
        while *stops.last().unwrap() > 0 {
            stops.push(prev_word_boundary(body, *stops.last().unwrap()));
        }
        let text: Vec<&str> = stops.windows(2).map(|w| &body[w[1]..w[0]]).collect();
        assert_eq!(text, ["baz", "  ", "\n", "ünï", ", ", "bar", "foo  "]);
    }

    #[test]
    fn word_and_line_bounds() {
        let body = "one two_2 ünï\nnext";
        assert_eq!(word_range(body, 5), Some(4..9));
        assert_eq!(word_range(body, 9), Some(4..9));
        assert_eq!(word_range(body, 10), Some(10..15));
        assert_eq!(word_range("a  b", 2), None);
        assert_eq!((line_start(body, 5), line_end(body, 5)), (0, 15));
        assert_eq!((line_start(body, 17), line_end(body, 17)), (16, body.len()));
    }

    #[test]
    fn unclosed_markers_stay_visible_as_plain_text() {
        for source in ["[", "[[", "[[Ro", "a [[Ro", "*x", "`x", "ünï [[é"] {
            let layout = build_layout(source);
            let shown: String = layout.blocks[0]
                .runs
                .iter()
                .map(|run| &source[run.range.clone()])
                .collect();
            assert_eq!(shown, source);
        }
    }

    #[test]
    fn link_context_finds_unfinished_links() {
        let source = "See [[Ro";
        let context = link_context(source, source.len()).expect("inside link");
        assert_eq!((context.open, context.query_start), (4, 6));
        assert_eq!(context.replace_end, source.len());

        // An existing closing `]]` is replaced along with the text.
        let source = "See [[Ro]] now";
        let context = link_context(source, 8).expect("inside closed link");
        assert_eq!(context.replace_end, 10);

        // Past the link, on another line, or before any `[[`: no context.
        assert_eq!(link_context("See [[Rome]] now", 14), None);
        assert_eq!(link_context("[[Ro\nme", 7), None);
        assert_eq!(link_context("plain text", 5), None);

        // A later link on the same line is not swallowed.
        let source = "[[Ro and [[Rome]]";
        let context = link_context(source, 4).expect("inside link");
        assert_eq!(context.replace_end, 4);
    }

    #[test]
    fn clicks_hit_only_complete_links() {
        let source = "a [[Rome]] b";
        let layout = build_layout(source);
        assert_eq!(wiki_link_at(source, &layout, 1), None);
        let (range, title) = wiki_link_at(source, &layout, 5).expect("link");
        assert_eq!((range, title.as_str()), (2..10, "Rome"));
        assert_eq!(wiki_link_at(source, &layout, 10), None);
    }

    #[test]
    fn line_boundary_cursor_belongs_to_one_block() {
        let source = "ab\ncd\n";
        let layout = build_layout(source);
        // "ab\n", "cd\n", and a trailing empty line.
        assert_eq!(layout.blocks.len(), 3);
        assert_eq!(block_index_for_cursor(&layout, 2), Some(0));
        assert_eq!(block_index_for_cursor(&layout, 3), Some(1));
        assert_eq!(block_index_for_cursor(&layout, 5), Some(1));
        assert_eq!(block_index_for_cursor(&layout, 6), Some(2));
    }

    #[test]
    fn layout_marks_headings_and_wiki_links() {
        let source = "# Rome\nSee [[Caesar]].\n";
        let layout = build_layout(source);
        assert_eq!(layout.blocks[0].kind, BlockKind::Heading(1));
        assert!(
            layout.blocks[1]
                .runs
                .iter()
                .any(|run| run.kind == RunKind::WikiLink)
        );
        let wiki = layout.blocks[1]
            .runs
            .iter()
            .find(|run| run.kind == RunKind::WikiLink)
            .expect("wiki run");
        assert_eq!(&source[wiki.range.clone()], "[[Caesar]]");
    }
}
