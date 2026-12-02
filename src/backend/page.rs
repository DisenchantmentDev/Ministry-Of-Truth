use std::fs;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::backend::buffers::TextBuf;
use crate::backend::conflict::ConflictMeta;
use crate::backend::error::{MotError, Result};
use crate::backend::event::{EventMeta, EventType};
use crate::backend::location::LocationMeta;
use crate::backend::nation::{format_hex_color, parse_hex_color, NationMeta, Relation};
use crate::backend::player::PlayerMeta;

/// Which structured record a markdown file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PageKind {
    Note,
    Nation,
    Player,
    Event,
    Location,
    Conflict,
}

impl PageKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Nation => "Nation",
            Self::Player => "Player",
            Self::Event => "Event",
            Self::Location => "Location",
            Self::Conflict => "Conflict",
        }
    }
}

/// Fields on a plain note. Project-wide settings live on the root `index.md`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NoteMeta {
    /// Day the campaign is on. Meaningful only on the project root note.
    pub current_day: Option<i32>,
}

/// Kind-specific frontmatter payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageData {
    Note(NoteMeta),
    Nation(NationMeta),
    Player(PlayerMeta),
    Event(EventMeta),
    Location(LocationMeta),
    Conflict(ConflictMeta),
}

impl PageData {
    pub(crate) fn kind(&self) -> PageKind {
        match self {
            Self::Note(_) => PageKind::Note,
            Self::Nation(_) => PageKind::Nation,
            Self::Player(_) => PageKind::Player,
            Self::Event(_) => PageKind::Event,
            Self::Location(_) => PageKind::Location,
            Self::Conflict(_) => PageKind::Conflict,
        }
    }
}

/// Identity, title, and structured fields for one markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frontmatter {
    pub id: Uuid,
    pub title: String,
    pub data: PageData,
}

impl Frontmatter {
    pub(crate) fn note(title: String) -> Self {
        Self::new(title, PageData::Note(NoteMeta::default()))
    }

    pub(crate) fn nation(title: String) -> Self {
        Self::new(title, PageData::Nation(NationMeta::default()))
    }

    pub(crate) fn player(title: String) -> Self {
        Self::new(title, PageData::Player(PlayerMeta::default()))
    }

    pub(crate) fn event(title: String, event_type: EventType) -> Self {
        Self::new(title, PageData::Event(EventMeta::new(event_type)))
    }

    pub(crate) fn location(title: String) -> Self {
        Self::new(title, PageData::Location(LocationMeta::default()))
    }

    pub(crate) fn conflict(title: String) -> Self {
        Self::new(title, PageData::Conflict(ConflictMeta::default()))
    }

    fn new(title: String, data: PageData) -> Self {
        Self {
            id: Uuid::new_v4(),
            title,
            data,
        }
    }

    pub(crate) fn kind(&self) -> PageKind {
        self.data.kind()
    }

    pub(crate) fn note_mut(&mut self) -> Option<&mut NoteMeta> {
        match &mut self.data {
            PageData::Note(meta) => Some(meta),
            _ => None,
        }
    }

    pub(crate) fn nation_mut(&mut self) -> Option<&mut NationMeta> {
        match &mut self.data {
            PageData::Nation(meta) => Some(meta),
            _ => None,
        }
    }

    pub(crate) fn player_mut(&mut self) -> Option<&mut PlayerMeta> {
        match &mut self.data {
            PageData::Player(meta) => Some(meta),
            _ => None,
        }
    }

    pub(crate) fn event_mut(&mut self) -> Option<&mut EventMeta> {
        match &mut self.data {
            PageData::Event(meta) => Some(meta),
            _ => None,
        }
    }

    pub(crate) fn conflict_mut(&mut self) -> Option<&mut ConflictMeta> {
        match &mut self.data {
            PageData::Conflict(meta) => Some(meta),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn location_mut(&mut self) -> Option<&mut LocationMeta> {
        match &mut self.data {
            PageData::Location(meta) => Some(meta),
            _ => None,
        }
    }

    /// Trim text fields and drop blank list rows before writing.
    pub(crate) fn normalize(&mut self) {
        self.title = self.title.trim().to_owned();
        match &mut self.data {
            PageData::Note(_) => {}
            PageData::Nation(meta) => {
                drop_orphan_time(meta.founded, &mut meta.founded_time);
                meta.location = meta.location.trim().to_owned();
                trim_list(&mut meta.leaders);
                meta.relations
                    .retain(|relation| !relation.target.trim().is_empty());
                for relation in &mut meta.relations {
                    relation.target = relation.target.trim().to_owned();
                }
            }
            PageData::Player(meta) => {
                drop_orphan_time(meta.death, &mut meta.death_time);
                meta.nation = trimmed_option(meta.nation.take());
                meta.discord = trimmed_option(meta.discord.take());
                meta.minecraft_username = trimmed_option(meta.minecraft_username.take());
                meta.minecraft_uuid = trimmed_option(meta.minecraft_uuid.take());
            }
            PageData::Event(meta) => {
                drop_orphan_time(meta.day, &mut meta.time);
                meta.location = meta.location.trim().to_owned();
                trim_list(&mut meta.nations);
                trim_list(&mut meta.participants);
            }
            PageData::Location(meta) => trim_list(&mut meta.groups),
            PageData::Conflict(meta) => {
                drop_orphan_time(meta.start, &mut meta.start_time);
                drop_orphan_time(meta.end, &mut meta.end_time);
                trim_list(&mut meta.groups);
                trim_list(&mut meta.individuals);
                meta.order_days();
            }
        }
    }
}

/// A time of day means nothing without a day, so clear it.
fn drop_orphan_time(day: Option<i32>, time: &mut Option<u32>) {
    if day.is_none() {
        *time = None;
    }
}

fn trim_list(values: &mut Vec<String>) {
    values.retain(|value| !value.trim().is_empty());
    for value in values {
        *value = value.trim().to_owned();
    }
}

fn trimmed_option(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// A markdown page on disk. The body lives in a rope and is loaded on demand.
#[derive(Debug, Clone)]
pub struct Page {
    pub path: PathBuf,
    pub frontmatter: Frontmatter,
    pub body: TextBuf,
}

impl Page {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)?;
        let (frontmatter, body) = parse_document(&text)?;
        Ok(Self {
            path: path.to_path_buf(),
            frontmatter,
            body: TextBuf::from_string(&body),
        })
    }

    pub(crate) fn write(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = write_document(&self.frontmatter, &self.body.contents())?;
        fs::write(&self.path, text)?;
        Ok(())
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct StoredFrontmatter {
    id: Uuid,
    kind: PageKind,
    title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    leaders: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    founded: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    founded_time: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    relations: Vec<Relation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    discord: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minecraft_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minecraft_uuid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    death: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    death_time: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    day: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time: Option<u32>,
    /// Project current day. Written only on the root note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    current_day: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_type: Option<EventType>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    nations: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    participants: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    individuals: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start_time: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_time: Option<u32>,
}

impl StoredFrontmatter {
    fn from_frontmatter(frontmatter: &Frontmatter) -> Self {
        let mut stored = Self {
            id: frontmatter.id,
            kind: frontmatter.kind(),
            title: frontmatter.title.clone(),
            leaders: Vec::new(),
            location: String::new(),
            founded: None,
            founded_time: None,
            relations: Vec::new(),
            color: None,
            nation: None,
            discord: None,
            minecraft_username: None,
            minecraft_uuid: None,
            death: None,
            death_time: None,
            day: None,
            time: None,
            current_day: None,
            event_type: None,
            nations: Vec::new(),
            participants: Vec::new(),
            groups: Vec::new(),
            individuals: Vec::new(),
            start: None,
            start_time: None,
            end: None,
            end_time: None,
        };
        match &frontmatter.data {
            PageData::Note(meta) => {
                stored.current_day = meta.current_day;
            }
            PageData::Nation(meta) => {
                stored.leaders.clone_from(&meta.leaders);
                stored.location.clone_from(&meta.location);
                stored.founded = meta.founded;
                stored.founded_time = meta.founded_time;
                stored.relations.clone_from(&meta.relations);
                stored.color = meta.color.map(format_hex_color);
            }
            PageData::Player(meta) => {
                stored.nation.clone_from(&meta.nation);
                stored.discord.clone_from(&meta.discord);
                stored.minecraft_username.clone_from(&meta.minecraft_username);
                stored.minecraft_uuid.clone_from(&meta.minecraft_uuid);
                stored.death = meta.death;
                stored.death_time = meta.death_time;
            }
            PageData::Event(meta) => {
                stored.day = meta.day;
                stored.time = meta.time;
                stored.event_type = Some(meta.event_type);
                stored.nations.clone_from(&meta.nations);
                stored.participants.clone_from(&meta.participants);
                stored.location.clone_from(&meta.location);
            }
            PageData::Location(meta) => {
                stored.groups.clone_from(&meta.groups);
            }
            PageData::Conflict(meta) => {
                stored.start = meta.start;
                stored.start_time = meta.start_time;
                stored.end = meta.end;
                stored.end_time = meta.end_time;
                stored.groups.clone_from(&meta.groups);
                stored.individuals.clone_from(&meta.individuals);
            }
        }
        stored
    }

    fn into_frontmatter(self) -> Frontmatter {
        let data = match self.kind {
            PageKind::Note => PageData::Note(NoteMeta {
                current_day: self.current_day,
            }),
            PageKind::Nation => PageData::Nation(NationMeta {
                leaders: self.leaders,
                location: self.location,
                founded: self.founded,
                founded_time: self.founded_time,
                relations: self.relations,
                color: self.color.as_deref().and_then(parse_hex_color),
            }),
            PageKind::Player => PageData::Player(PlayerMeta {
                nation: self.nation,
                discord: self.discord,
                minecraft_username: self.minecraft_username,
                minecraft_uuid: self.minecraft_uuid,
                death: self.death,
                death_time: self.death_time,
            }),
            PageKind::Event => PageData::Event(EventMeta {
                day: self.day,
                time: self.time,
                event_type: self.event_type.unwrap_or_default(),
                nations: self.nations,
                participants: self.participants,
                location: self.location,
            }),
            PageKind::Location => PageData::Location(LocationMeta {
                groups: self.groups,
            }),
            PageKind::Conflict => PageData::Conflict(ConflictMeta {
                start: self.start,
                start_time: self.start_time,
                end: self.end,
                end_time: self.end_time,
                groups: self.groups,
                individuals: self.individuals,
            }),
        };
        Frontmatter {
            id: self.id,
            title: self.title,
            data,
        }
    }
}

pub(crate) fn parse_document(text: &str) -> Result<(Frontmatter, String)> {
    let (yaml, body) = split_frontmatter(text)?;
    let stored: StoredFrontmatter = serde_yml::from_str(yaml)?;
    Ok((stored.into_frontmatter(), normalize_newlines(body)))
}

/// Use `\n` for every line break so editors and preview agree on them.
pub(crate) fn normalize_newlines(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

pub(crate) fn write_document(frontmatter: &Frontmatter, body: &str) -> Result<String> {
    let yaml = serde_yml::to_string(&StoredFrontmatter::from_frontmatter(frontmatter))?;
    let mut out = String::from("---\n");
    out.push_str(&yaml);
    if !yaml.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("---\n");
    out.push_str(body);
    Ok(out)
}

fn split_frontmatter(text: &str) -> Result<(&str, &str)> {
    let rest = if let Some(rest) = text.strip_prefix("---\r\n") {
        rest
    } else if let Some(rest) = text.strip_prefix("---\n") {
        rest
    } else {
        return Err(MotError::new("page is missing frontmatter"));
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" {
            let yaml = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return Ok((yaml, body));
        }
        offset += line.len();
    }
    Err(MotError::new("page frontmatter is not closed"))
}

#[cfg(test)]
mod tests {
    use super::{parse_document, write_document, Frontmatter};
    use crate::backend::event::EventType;
    use crate::backend::nation::{Relation, Stance};

    #[test]
    fn frontmatter_round_trip() {
        let mut nation = Frontmatter::nation("Rome".to_owned());
        {
            let meta = nation.nation_mut().expect("nation");
            meta.leaders = vec!["Caesar".to_owned()];
            meta.location = "Italy".to_owned();
            meta.founded = Some(-10);
            meta.founded_time = Some(15);
            meta.color = Some([200, 30, 30]);
            meta.relations = vec![Relation {
                target: "Gaul".to_owned(),
                stance: Stance::Hostile,
            }];
        }
        assert_round_trip(&nation, "The republic.\n");

        let mut player = Frontmatter::player("Caesar".to_owned());
        {
            let meta = player.player_mut().expect("player");
            meta.nation = Some("Rome".to_owned());
            meta.discord = Some("caesar".to_owned());
            meta.minecraft_username = Some("CaesarMC".to_owned());
            meta.minecraft_uuid = Some("11111111-2222-3333-4444-555555555555".to_owned());
            meta.death = Some(4);
            meta.death_time = Some(125);
        }
        assert_round_trip(&player, "Notes.\n");

        let mut event = Frontmatter::event("Ides".to_owned(), EventType::Assassination);
        {
            let meta = event.event_mut().expect("event");
            meta.day = Some(3);
            meta.time = Some(60);
            meta.nations = vec!["Rome".to_owned()];
            meta.participants = vec!["Brutus".to_owned(), "Caesar".to_owned()];
            meta.location = "Senate".to_owned();
        }
        assert_round_trip(&event, "## Target\n");

        let mut location = Frontmatter::location("Highlands".to_owned());
        location.location_mut().expect("location").groups =
            vec!["Rome".to_owned(), "Gaul".to_owned()];
        assert_round_trip(&location, "Rugged.\n");

        let mut conflict = Frontmatter::conflict("Cold war".to_owned());
        {
            let meta = conflict.conflict_mut().expect("conflict");
            meta.start = Some(5);
            meta.start_time = Some(0);
            meta.end = Some(40);
            meta.end_time = Some(90);
            meta.groups = vec!["Rome".to_owned()];
            meta.individuals = vec!["Brutus".to_owned()];
        }
        assert_round_trip(&conflict, "Tense.\n");

        let mut note = Frontmatter::note("Campaign".to_owned());
        note.note_mut().expect("note").current_day = Some(12);
        assert_round_trip(&note, "Overview.\n");
    }

    #[test]
    fn old_files_without_times_still_load() {
        let text = "---\nid: 00000000-0000-0000-0000-000000000001\nkind: event\ntitle: Ides\nday: 3\n---\nBody\n";
        let (parsed, _) = parse_document(text).expect("parse");
        match parsed.data {
            super::PageData::Event(meta) => assert_eq!((meta.day, meta.time), (Some(3), None)),
            other => panic!("expected an event, got {other:?}"),
        }
    }

    #[test]
    fn normalize_drops_a_time_without_a_day() {
        let mut event = Frontmatter::event("Ides".to_owned(), EventType::Other);
        {
            let meta = event.event_mut().expect("event");
            meta.day = None;
            meta.time = Some(30);
        }
        event.normalize();
        assert_eq!(event.event_mut().expect("event").time, None);
    }

    fn assert_round_trip(frontmatter: &Frontmatter, body: &str) {
        let text = write_document(frontmatter, body).expect("write");
        let (parsed, parsed_body) = parse_document(&text).expect("parse");
        assert_eq!(&parsed, frontmatter);
        assert_eq!(parsed_body, body);
    }
}
