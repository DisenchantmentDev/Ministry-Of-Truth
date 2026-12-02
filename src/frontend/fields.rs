use std::collections::BTreeSet;

use egui::text::{CCursor, CCursorRange};
use egui::{EventFilter, Key, Modifiers};
use uuid::Uuid;

use crate::backend::{
    suggest_link_titles, EventType, NationMeta, PageData, PageKind, Project, Relation, Stance,
};
use crate::frontend::UiAction;

/// Most rows a link field's suggestion popup shows.
const MAX_SUGGESTIONS: usize = 8;

/// A structured header slot that can be shown, hidden, or force-revealed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum HeaderField {
    // Player
    Nation,
    Discord,
    MinecraftUsername,
    MinecraftUuid,
    DeathDay,
    // Nation
    Leaders,
    Location,
    FoundedDay,
    MapColor,
    // Event
    Day,
    EventType,
    EventLocation,
    EventNations,
    Participants,
    // Conflict
    StartDay,
    EndDay,
    ConflictGroups,
    Individuals,
    // Location
    Groups,
}

impl HeaderField {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Nation => "Nation",
            Self::Discord => "Discord",
            Self::MinecraftUsername => "Minecraft username",
            Self::MinecraftUuid => "Minecraft UUID",
            Self::DeathDay => "Death day",
            Self::Leaders => "Leaders",
            Self::Location => "Location",
            Self::FoundedDay => "Founded day",
            Self::MapColor => "Map color",
            Self::Day => "Day",
            Self::EventType => "Event type",
            Self::EventLocation => "Location",
            Self::EventNations => "Nations",
            Self::Participants => "Participants",
            Self::StartDay => "Start day",
            Self::EndDay => "End day",
            Self::ConflictGroups => "Groups",
            Self::Individuals => "Individuals",
            Self::Groups => "Groups",
        }
    }

    /// Every header field that exists for this page kind, in display order.
    pub(crate) fn all_for(kind: PageKind) -> &'static [Self] {
        match kind {
            PageKind::Player => &[
                Self::Nation,
                Self::Discord,
                Self::MinecraftUsername,
                Self::MinecraftUuid,
                Self::DeathDay,
            ],
            PageKind::Nation => &[
                Self::Leaders,
                Self::Location,
                Self::FoundedDay,
                Self::MapColor,
            ],
            PageKind::Event => &[
                Self::Day,
                Self::EventType,
                Self::EventLocation,
                Self::EventNations,
                Self::Participants,
            ],
            PageKind::Conflict => &[
                Self::StartDay,
                Self::EndDay,
                Self::ConflictGroups,
                Self::Individuals,
            ],
            PageKind::Location => &[Self::Groups],
            PageKind::Note => &[],
        }
    }

    pub(crate) fn is_default(self, kind: PageKind) -> bool {
        matches!(
            (kind, self),
            (PageKind::Player, Self::Nation | Self::Discord)
                | (
                    PageKind::Nation,
                    Self::Leaders | Self::Location | Self::FoundedDay | Self::MapColor
                )
                | (PageKind::Event, Self::Day | Self::EventType)
                | (PageKind::Conflict, Self::StartDay | Self::EndDay)
                | (PageKind::Location, Self::Groups)
        )
    }

    pub(crate) fn has_value(self, data: &PageData) -> bool {
        match (self, data) {
            (Self::Nation, PageData::Player(meta)) => {
                meta.nation.as_ref().is_some_and(|value| !value.is_empty())
            }
            (Self::Discord, PageData::Player(meta)) => {
                meta.discord.as_ref().is_some_and(|value| !value.is_empty())
            }
            (Self::MinecraftUsername, PageData::Player(meta)) => meta
                .minecraft_username
                .as_ref()
                .is_some_and(|value| !value.is_empty()),
            (Self::MinecraftUuid, PageData::Player(meta)) => meta
                .minecraft_uuid
                .as_ref()
                .is_some_and(|value| !value.is_empty()),
            (Self::DeathDay, PageData::Player(meta)) => meta.death.is_some(),
            (Self::Leaders, PageData::Nation(meta)) => !meta.leaders.is_empty(),
            (Self::Location, PageData::Nation(meta)) => !meta.location.is_empty(),
            (Self::FoundedDay, PageData::Nation(meta)) => meta.founded.is_some(),
            (Self::MapColor, PageData::Nation(_)) => true,
            (Self::Day, PageData::Event(meta)) => meta.day.is_some(),
            (Self::EventType, PageData::Event(_)) => true,
            (Self::EventLocation, PageData::Event(meta)) => !meta.location.is_empty(),
            (Self::EventNations, PageData::Event(meta)) => !meta.nations.is_empty(),
            (Self::Participants, PageData::Event(meta)) => !meta.participants.is_empty(),
            (Self::StartDay, PageData::Conflict(meta)) => meta.start.is_some(),
            (Self::EndDay, PageData::Conflict(meta)) => meta.end.is_some(),
            (Self::ConflictGroups, PageData::Conflict(meta)) => !meta.groups.is_empty(),
            (Self::Individuals, PageData::Conflict(meta)) => !meta.individuals.is_empty(),
            (Self::Groups, PageData::Location(meta)) => !meta.groups.is_empty(),
            _ => false,
        }
    }

    /// Prepare an empty field so it appears immediately after being picked from `+`.
    ///
    /// Day fields seed to 1. Lists and text stay empty; force-show keeps them visible.
    pub(crate) fn reveal(self, data: &mut PageData) {
        match (self, data) {
            (Self::DeathDay, PageData::Player(meta)) => {
                if meta.death.is_none() {
                    meta.death = Some(1);
                }
            }
            (Self::StartDay, PageData::Conflict(meta)) => {
                if meta.start.is_none() {
                    meta.start = Some(1);
                }
            }
            (Self::EndDay, PageData::Conflict(meta)) => {
                if meta.end.is_none() {
                    meta.end = Some(1);
                }
            }
            (Self::Day, PageData::Event(meta)) => {
                if meta.day.is_none() {
                    meta.day = Some(1);
                }
            }
            (Self::FoundedDay, PageData::Nation(meta)) => {
                if meta.founded.is_none() {
                    meta.founded = Some(1);
                }
            }
            _ => {}
        }
    }

    /// Clear the field's value so a non-default slot can hide again.
    pub(crate) fn clear(self, data: &mut PageData) {
        match (self, data) {
            (Self::Nation, PageData::Player(meta)) => meta.nation = None,
            (Self::Discord, PageData::Player(meta)) => meta.discord = None,
            (Self::MinecraftUsername, PageData::Player(meta)) => meta.minecraft_username = None,
            (Self::MinecraftUuid, PageData::Player(meta)) => meta.minecraft_uuid = None,
            (Self::DeathDay, PageData::Player(meta)) => {
                meta.death = None;
                meta.death_time = None;
            }
            (Self::Location, PageData::Nation(meta)) => meta.location.clear(),
            (Self::FoundedDay, PageData::Nation(meta)) => {
                meta.founded = None;
                meta.founded_time = None;
            }
            (Self::Leaders, PageData::Nation(meta)) => meta.leaders.clear(),
            (Self::MapColor, PageData::Nation(meta)) => meta.color = None,
            (Self::Day, PageData::Event(meta)) => {
                meta.day = None;
                meta.time = None;
            }
            (Self::EventLocation, PageData::Event(meta)) => meta.location.clear(),
            (Self::EventNations, PageData::Event(meta)) => meta.nations.clear(),
            (Self::Participants, PageData::Event(meta)) => meta.participants.clear(),
            (Self::StartDay, PageData::Conflict(meta)) => {
                meta.start = None;
                meta.start_time = None;
            }
            (Self::EndDay, PageData::Conflict(meta)) => {
                meta.end = None;
                meta.end_time = None;
            }
            (Self::ConflictGroups, PageData::Conflict(meta)) => meta.groups.clear(),
            (Self::Individuals, PageData::Conflict(meta)) => meta.individuals.clear(),
            (Self::Groups, PageData::Location(meta)) => meta.groups.clear(),
            _ => {}
        }
    }
}

/// Session-only set of fields the user revealed via `+` while still empty.
#[derive(Debug, Clone, Default)]
struct HeaderForceShow {
    fields: BTreeSet<HeaderField>,
}

fn force_show_id(page_id: Uuid) -> egui::Id {
    egui::Id::new(("header_force_show", page_id))
}

fn load_force_show(ui: &egui::Ui, page_id: Uuid) -> HeaderForceShow {
    ui.data(|data| data.get_temp(force_show_id(page_id)))
        .unwrap_or_default()
}

fn store_force_show(ui: &egui::Ui, page_id: Uuid, state: HeaderForceShow) {
    ui.data_mut(|data| data.insert_temp(force_show_id(page_id), state));
}

pub(crate) fn is_visible(
    field: HeaderField,
    kind: PageKind,
    data: &PageData,
    forced: &BTreeSet<HeaderField>,
) -> bool {
    field.is_default(kind) || field.has_value(data) || forced.contains(&field)
}

/// Frameless icon-like control used for quiet header actions.
fn quiet_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(text).frame(false).small())
}

/// Per-field popup state, kept in egui's temporary memory.
#[derive(Debug, Clone, Default)]
struct LinkEditState {
    /// Highlighted row in the popup.
    selected: usize,
    /// Text the highlight belongs to; the highlight resets when it changes.
    query: String,
    /// Text whose popup the user dismissed with Escape.
    dismissed: Option<String>,
}

/// Page titles of the given `kinds` worth offering for `text`.
/// Empty once the text already names such a page.
fn link_titles(project: &Project, kinds: &[PageKind], text: &str) -> Vec<String> {
    let titles: Vec<String> = suggest_link_titles(
        project
            .pages()
            .iter()
            .filter(|page| kinds.contains(&page.frontmatter.kind()))
            .map(|page| page.frontmatter.title.as_str())
            .filter(|title| !title.trim().is_empty()),
        text,
        MAX_SUGGESTIONS,
    )
    .into_iter()
    .map(str::to_owned)
    .collect();
    if titles.len() == 1 && titles[0].eq_ignore_ascii_case(text.trim()) {
        return Vec::new();
    }
    titles
}

/// Single-line field for a note title that suggests matching pages as you type.
///
/// Only pages of the given `kinds` are suggested. Arrow keys move the
/// highlight, Enter or Tab accepts it, and Escape hides the popup. Rows can
/// also be picked with the mouse.
pub(crate) fn link_edit(
    ui: &mut egui::Ui,
    project: &Project,
    kinds: &[PageKind],
    value: &mut String,
) -> egui::Response {
    let id = ui.next_auto_id();
    let mut state: LinkEditState = ui.data(|data| data.get_temp(id)).unwrap_or_default();
    if state.dismissed.as_deref() != Some(value.as_str()) {
        state.dismissed = None;
    }
    let mut changed = false;

    // Keys that drive the popup are consumed before the text edit sees them.
    let had_focus = ui.memory(|memory| memory.has_focus(id));
    if had_focus && state.dismissed.is_none() {
        let titles = link_titles(project, kinds, value);
        if !titles.is_empty() {
            let none = Modifiers::NONE;
            let (up, down, accept, escape) = ui.input_mut(|input| {
                let up = input.consume_key(none, Key::ArrowUp);
                let down = input.consume_key(none, Key::ArrowDown);
                let enter = input.consume_key(none, Key::Enter);
                let tab = input.consume_key(none, Key::Tab);
                (up, down, enter || tab, input.consume_key(none, Key::Escape))
            });
            let count = titles.len();
            let selected = state.selected.min(count - 1);
            if up {
                state.selected = (selected + count - 1) % count;
            } else if down {
                state.selected = (selected + 1) % count;
            }
            if accept {
                accept_title(ui, id, value, &titles[selected]);
                changed = true;
                state.query.clear();
                state.selected = 0;
            } else if escape {
                state.dismissed = Some(value.clone());
            }
        }
    }

    let mut response = ui.add(egui::TextEdit::singleline(value).id(id));

    // `had_focus` keeps the popup alive on the frame a press on a row steals focus.
    if (had_focus || response.has_focus()) && state.dismissed.is_none() {
        let titles = link_titles(project, kinds, value);
        if titles.is_empty() {
            state.query.clear();
        } else {
            if state.query != *value {
                state.query = value.clone();
                state.selected = 0;
            }
            state.selected = state.selected.min(titles.len() - 1);
            if response.has_focus() {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        id,
                        EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            // Tab and Escape belong to the popup while it is open.
                            tab: true,
                            escape: true,
                        },
                    );
                });
            }
            let anchor = response.rect.left_bottom() + egui::vec2(0.0, 2.0);
            let width = response.rect.width();
            if let Some(index) = suggestion_popup(ui, id, &titles, state.selected, anchor, width) {
                accept_title(ui, id, value, &titles[index]);
                changed = true;
                response.request_focus();
                state.query.clear();
                state.selected = 0;
            }
        }
    }
    if changed {
        response.mark_changed();
    }

    ui.data_mut(|data| data.insert_temp(id, state));
    response
}

/// Replace the field text with `title` and put the caret at its end.
fn accept_title(ui: &egui::Ui, id: egui::Id, value: &mut String, title: &str) {
    *value = title.to_owned();
    let mut edit_state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    edit_state
        .cursor
        .set_char_range(Some(CCursorRange::one(CCursor::new(title.chars().count()))));
    edit_state.store(ui.ctx(), id);
}

/// Floating list under the field. Returns the row pressed with the mouse.
///
/// Rows react on press, not release: the press takes focus from the field,
/// and by release the popup would already be gone.
fn suggestion_popup(
    ui: &egui::Ui,
    id: egui::Id,
    titles: &[String],
    selected: usize,
    anchor: egui::Pos2,
    min_width: f32,
) -> Option<usize> {
    let mut picked = None;
    egui::Area::new(id.with("link_suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(anchor)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(min_width.max(180.0));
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

pub(crate) fn optional_text(ui: &mut egui::Ui, label: &str, value: &mut Option<String>) {
    let mut text = value.clone().unwrap_or_default();
    let changed = ui
        .horizontal(|ui| {
            ui.label(label);
            ui.text_edit_singleline(&mut text).changed()
        })
        .inner;
    if changed {
        *value = if text.is_empty() { None } else { Some(text) };
    }
}

/// Like `optional_text`, but the value names a page and is autocompleted.
pub(crate) fn optional_link(
    ui: &mut egui::Ui,
    project: &Project,
    kinds: &[PageKind],
    label: &str,
    value: &mut Option<String>,
) -> egui::Response {
    let mut text = value.clone().unwrap_or_default();
    let response = ui
        .horizontal(|ui| {
            ui.label(label);
            link_edit(ui, project, kinds, &mut text)
        })
        .inner;
    if response.changed() {
        *value = if text.is_empty() { None } else { Some(text) };
    }
    response
}

/// An optional day with no time of day.
///
/// When unset, a quiet control seeds day 1. When set, a clear control removes it.
pub(crate) fn optional_day(ui: &mut egui::Ui, label: &str, day: &mut Option<i32>) {
    ui.horizontal(|ui| {
        ui.label(label);
        match day.as_mut() {
            Some(day_value) => {
                ui.add(egui::DragValue::new(day_value));
                if quiet_button(ui, "×")
                    .on_hover_text("Clear day")
                    .clicked()
                {
                    *day = None;
                }
            }
            None => {
                if quiet_button(ui, "+")
                    .on_hover_text("Set day")
                    .clicked()
                {
                    *day = Some(1);
                } else {
                    ui.label(egui::RichText::new("unset").small().weak());
                }
            }
        }
    });
}

/// An optional day, plus an optional time of day once a day is set.
///
/// `time` is minutes into the day's session: 0:00 is the start of the day and
/// 1:00 is an hour in. Clearing the day clears the time.
pub(crate) fn optional_day_time(
    ui: &mut egui::Ui,
    label: &str,
    day: &mut Option<i32>,
    time: &mut Option<u32>,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        match day.as_mut() {
            Some(day_value) => {
                ui.add(egui::DragValue::new(day_value));
                if quiet_button(ui, "×")
                    .on_hover_text("Clear day")
                    .clicked()
                {
                    *day = None;
                    *time = None;
                    return;
                }

                match time.as_mut() {
                    Some(minutes) => {
                        let mut hours = *minutes / 60;
                        let mut mins = *minutes % 60;
                        let hours_changed = ui
                            .add(egui::DragValue::new(&mut hours).range(0..=9999).suffix("h"))
                            .changed();
                        let mins_changed = ui
                            .add(egui::DragValue::new(&mut mins).range(0..=59).suffix("m"))
                            .changed();
                        if hours_changed || mins_changed {
                            *minutes = hours * 60 + mins;
                        }
                        if quiet_button(ui, "×")
                            .on_hover_text("Clear time")
                            .clicked()
                        {
                            *time = None;
                        }
                    }
                    None => {
                        if quiet_button(ui, "+ time")
                            .on_hover_text("Time into the day's session (0:00 is the start)")
                            .clicked()
                        {
                            *time = Some(0);
                        }
                    }
                }
            }
            None => {
                if quiet_button(ui, "+")
                    .on_hover_text("Set day")
                    .clicked()
                {
                    *day = Some(1);
                } else {
                    ui.label(egui::RichText::new("unset").small().weak());
                }
            }
        }
    });
}

/// Default day/time row that can stay unset (e.g. conflict end = ongoing).
///
/// Does not auto-seed: clearing leaves `None` visible with `unset_hint`.
pub(crate) fn default_day_time(
    ui: &mut egui::Ui,
    label: &str,
    day: &mut Option<i32>,
    time: &mut Option<u32>,
    unset_hint: &str,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        match day.as_mut() {
            Some(day_value) => {
                ui.add(egui::DragValue::new(day_value));
                if quiet_button(ui, "×")
                    .on_hover_text("Clear day")
                    .clicked()
                {
                    *day = None;
                    *time = None;
                    return;
                }
                match time.as_mut() {
                    Some(minutes) => {
                        let mut hours = *minutes / 60;
                        let mut mins = *minutes % 60;
                        let hours_changed = ui
                            .add(egui::DragValue::new(&mut hours).range(0..=9999).suffix("h"))
                            .changed();
                        let mins_changed = ui
                            .add(egui::DragValue::new(&mut mins).range(0..=59).suffix("m"))
                            .changed();
                        if hours_changed || mins_changed {
                            *minutes = hours * 60 + mins;
                        }
                        if quiet_button(ui, "×")
                            .on_hover_text("Clear time")
                            .clicked()
                        {
                            *time = None;
                        }
                    }
                    None => {
                        if quiet_button(ui, "+ time")
                            .on_hover_text("Time into the day's session (0:00 is the start)")
                            .clicked()
                        {
                            *time = Some(0);
                        }
                    }
                }
            }
            None => {
                if quiet_button(ui, "+")
                    .on_hover_text("Set day")
                    .clicked()
                {
                    *day = Some(1);
                } else {
                    ui.label(egui::RichText::new(unset_hint).small().weak());
                }
            }
        }
    });
}

pub(crate) fn event_type(ui: &mut egui::Ui, value: &mut EventType) {
    ui.horizontal(|ui| {
        ui.label("Event type");
        egui::ComboBox::from_id_salt("event_type")
            .selected_text(value.label())
            .show_ui(ui, |ui| {
                for kind in EventType::ALL {
                    ui.selectable_value(value, kind, kind.label());
                }
            });
    });
}

pub(crate) fn string_list(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    values: &mut Vec<String>,
    project: &Project,
    kinds: &[PageKind],
) -> UiAction {
    string_list_dismissable(ui, id, label, values, project, kinds, None)
}

/// Like [`string_list`], with an optional control to hide the whole field.
pub(crate) fn string_list_dismissable(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    values: &mut Vec<String>,
    project: &Project,
    kinds: &[PageKind],
    mut dismiss: Option<&mut bool>,
) -> UiAction {
    let mut action = UiAction::None;
    let mut remove = None;
    ui.horizontal(|ui| {
        ui.label(label);
        if quiet_button(ui, "+")
            .on_hover_text(format!("Add {label}"))
            .clicked()
        {
            values.push(String::new());
        }
        if let Some(flag) = dismiss.as_deref_mut() {
            if quiet_button(ui, "×")
                .on_hover_text("Remove field")
                .clicked()
            {
                *flag = true;
            }
        }
    });
    for (index, value) in values.iter_mut().enumerate() {
        ui.push_id((id, index), |ui| {
            ui.horizontal(|ui| {
                link_edit(ui, project, kinds, value);
                if let Some(page) = project.resolve_title(value) {
                    if quiet_button(ui, "↗")
                        .on_hover_text("Open")
                        .clicked()
                    {
                        action = UiAction::OpenPage(page);
                    }
                }
                if quiet_button(ui, "×")
                    .on_hover_text("Remove")
                    .clicked()
                {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        values.remove(index);
    }
    action
}

pub(crate) fn relations(ui: &mut egui::Ui, values: &mut Vec<Relation>, project: &Project) -> UiAction {
    let mut action = UiAction::None;
    let mut remove = None;
    ui.horizontal(|ui| {
        ui.label("Relations");
        if quiet_button(ui, "+")
            .on_hover_text("Add relation")
            .clicked()
        {
            values.push(Relation {
                target: String::new(),
                stance: Stance::Neutral,
            });
        }
    });
    for (index, relation) in values.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                link_edit(ui, project, &[PageKind::Nation], &mut relation.target);
                egui::ComboBox::from_id_salt("stance")
                    .selected_text(relation.stance.label())
                    .show_ui(ui, |ui| {
                        for stance in Stance::ALL {
                            ui.selectable_value(&mut relation.stance, stance, stance.label());
                        }
                    });
                if let Some(page) = project.resolve_title(&relation.target) {
                    if quiet_button(ui, "↗")
                        .on_hover_text("Open")
                        .clicked()
                    {
                        action = UiAction::OpenPage(page);
                    }
                }
                if quiet_button(ui, "×")
                    .on_hover_text("Remove")
                    .clicked()
                {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        values.remove(index);
    }
    action
}

/// A labeled text field that suggests pages of the given `kinds`.
pub(crate) fn link_text(
    ui: &mut egui::Ui,
    project: &Project,
    kinds: &[PageKind],
    label: &str,
    value: &mut String,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        link_edit(ui, project, kinds, value);
    });
}

/// Color picker for a nation's map tint. Unset colors show the derived default.
pub(crate) fn nation_color(ui: &mut egui::Ui, id: Uuid, meta: &mut NationMeta) {
    ui.horizontal(|ui| {
        ui.label("Map color");
        let mut rgb = meta.color_for(id);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            meta.color = Some(rgb);
        }
        if meta.color.is_some() {
            if quiet_button(ui, "↺")
                .on_hover_text("Use the automatic color")
                .clicked()
            {
                meta.color = None;
            }
        } else {
            ui.label(egui::RichText::new("automatic").small().weak());
        }
    });
}

/// Draw the `+` menu of currently hidden header fields. Returns the picked field.
pub(crate) fn add_field_menu(
    ui: &mut egui::Ui,
    kind: PageKind,
    data: &PageData,
    forced: &BTreeSet<HeaderField>,
) -> Option<HeaderField> {
    let hidden: Vec<HeaderField> = HeaderField::all_for(kind)
        .iter()
        .copied()
        .filter(|field| !is_visible(*field, kind, data, forced))
        .collect();
    if hidden.is_empty() {
        return None;
    }
    let mut picked = None;
    let response = quiet_button(ui, "+").on_hover_text("Add field");
    // Avoid Popup::menu's justified layout + default 600px area width, which
    // stretches every row and can wrap labels. Size the menu to its text instead.
    egui::Popup::from_toggle_button_response(&response)
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down(egui::Align::Min))
        .width(0.0)
        .style(egui::containers::menu::menu_style)
        .show(|ui| {
            for field in hidden {
                let item = egui::Button::new(field.label())
                    .wrap_mode(egui::TextWrapMode::Extend)
                    .frame(false);
                if ui.add(item).clicked() {
                    picked = Some(field);
                    ui.close();
                }
            }
        });
    picked
}

/// Load force-show state, run `body`, then persist any updates.
pub(crate) fn with_force_show<R>(
    ui: &mut egui::Ui,
    page_id: Uuid,
    body: impl FnOnce(&mut egui::Ui, &mut BTreeSet<HeaderField>) -> R,
) -> R {
    let mut state = load_force_show(ui, page_id);
    let result = body(ui, &mut state.fields);
    store_force_show(ui, page_id, state);
    result
}

/// Drop force-show for fields that now have a value (no longer need the override)
/// and for fields that were cleared while not default.
pub(crate) fn sync_force_show(
    kind: PageKind,
    data: &PageData,
    forced: &mut BTreeSet<HeaderField>,
) {
    let stale: Vec<HeaderField> = forced
        .iter()
        .copied()
        .filter(|field| field.is_default(kind) || field.has_value(data))
        .collect();
    for field in stale {
        forced.remove(&field);
    }
}
