mod blame;
mod buffers;
mod conflict;
mod error;
mod event;
mod links;
mod location;
mod map;
mod nation;
mod page;
mod player;
mod project;
mod templates;
mod timeline;

#[cfg(test)]
pub(crate) use blame::test_author;
pub(crate) use blame::{
    assign_lines, line_index_at, same_folder, split_lines, Author, BlameFile, BlameMark, BlameSpan,
    DEFAULT_AUTHOR_COLOR, MIXED_BLAME_COLOR,
};
pub(crate) use buffers::TextBuf;
pub(crate) use error::{MotError, Result};
pub(crate) use event::EventType;
pub(crate) use links::{
    render_wiki_links, rewrite_title_fields, rewrite_wiki_links, suggest_link_titles, RenderedLink,
};
pub(crate) use map::{
    format_claim_area, BlockOverride, BlockPos, BlockRect, BlockRegion, ChunkPos, ChunkRect,
    ClaimChange, ClaimEdit, ClaimEditor, ClaimLayer, MapDoc, MapMeta, CHUNK_BLOCKS,
};
pub(crate) use nation::{derived_color, NationMeta, Relation, Stance};
pub(crate) use page::{parse_document, Frontmatter, Page, PageData, PageKind};
pub(crate) use project::{
    parse_start_date, AggregateStatus, NationInfo, PageSummary, Project, ProjectMeta, SavedPage,
    EVENTS_DIR,
};
pub(crate) use templates::{instantiate, TemplateKind};
pub(crate) use timeline::{
    collect_timeline, format_time, is_planned, layout_timeline, ConflictSpan, TimePoint, TimelineEntry,
    TimelineKind, TimelineLayout, TimelineRow,
};
