use std::path::Path;

use egui_commonmark::CommonMarkCache;

use uuid::Uuid;

use crate::backend::{EVENTS_DIR, PageData, PageKind, Project, TemplateKind, format_claim_area};
use crate::frontend::fields;
use crate::frontend::layout::{CONTENT_WIDTH, centered_column};
use crate::frontend::live_markdown::{self, BlamePaint, LiveMarkdownState};
use crate::frontend::preview;
use crate::frontend::session::{EditMode, NationTab, OpenPage};
use crate::frontend::{Dialog, UiAction};

/// Page kinds a "Location" field can point at.
const LOCATION_KINDS: [PageKind; 2] = [PageKind::Location, PageKind::Nation];

pub(crate) fn show(
    ui: &mut egui::Ui,
    project: &Project,
    open: &mut OpenPage,
    mode: &mut EditMode,
    nation_tab: &mut NationTab,
    cache: &mut CommonMarkCache,
    live_markdown: &mut LiveMarkdownState,
    show_blame: bool,
) -> UiAction {
    egui::ScrollArea::vertical()
        .id_salt("page_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            centered_column(ui, CONTENT_WIDTH, |ui| {
                page_contents(
                    ui,
                    project,
                    open,
                    mode,
                    nation_tab,
                    cache,
                    live_markdown,
                    show_blame,
                )
            })
        })
        .inner
}

fn page_contents(
    ui: &mut egui::Ui,
    project: &Project,
    open: &mut OpenPage,
    mode: &mut EditMode,
    nation_tab: &mut NationTab,
    cache: &mut CommonMarkCache,
    live_markdown: &mut LiveMarkdownState,
    show_blame: bool,
) -> UiAction {
    ui.label(
        egui::RichText::new(open.frontmatter.kind().label().to_uppercase())
            .small()
            .weak(),
    );
    let title = ui.add(
        egui::TextEdit::singleline(&mut open.frontmatter.title)
            .font(egui::TextStyle::Heading)
            .hint_text("Untitled")
            .desired_width(f32::INFINITY)
            .frame(egui::Frame::new()),
    );
    // The title is the page's name in the tree and on disk, so it is applied
    // when editing ends (Enter or leaving the field), not on every keystroke.
    // Escape abandons the edit.
    let mut action = UiAction::None;
    let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
    if (title.has_focus() || title.lost_focus()) && escaped {
        open.frontmatter.title = open.saved_frontmatter.title.clone();
        title.surrender_focus();
    } else if title.lost_focus() && open.frontmatter.title != open.saved_frontmatter.title {
        action = UiAction::SubmitRenamePage {
            id: open.id,
            title: open.frontmatter.title.clone(),
        };
    }
    ui.add_space(4.0);
    // Folder notes have no structured fields. The project root note holds
    // campaign-wide settings such as the current day.
    let show_fields = match &open.frontmatter.data {
        PageData::Note(_) => project.is_root_page(&open.path),
        _ => true,
    };
    if show_fields {
        let fields = egui::Frame::group(ui.style())
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                header(ui, project, open)
            })
            .inner;
        action = merge(action, fields);
    }
    ui.add_space(8.0);
    if open.frontmatter.kind() == PageKind::Nation {
        action = merge(
            action,
            nation_body(
                ui,
                project,
                open,
                mode,
                nation_tab,
                cache,
                live_markdown,
                show_blame,
            ),
        );
    } else {
        action = merge(
            action,
            notes(ui, project, open, mode, cache, live_markdown, show_blame),
        );
    }
    action
}

fn header(ui: &mut egui::Ui, project: &Project, open: &mut OpenPage) -> UiAction {
    let page_id = open.frontmatter.id;
    let kind = open.frontmatter.kind();
    if matches!(&open.frontmatter.data, PageData::Note(_)) {
        if let PageData::Note(meta) = &mut open.frontmatter.data {
            fields::optional_day(ui, "Current day", &mut meta.current_day);
            ui.label(
                egui::RichText::new(
                    "Timeline entries after this day are shown as planned.",
                )
                .small()
                .weak(),
            );
        }
        return UiAction::None;
    }

    fields::with_force_show(ui, page_id, |ui, forced| {
        fields::sync_force_show(kind, &open.frontmatter.data, forced);
        let mut action = UiAction::None;
        for field in fields::HeaderField::all_for(kind) {
            if !fields::is_visible(*field, kind, &open.frontmatter.data, forced) {
                continue;
            }
            let can_dismiss = !field.is_default(kind);
            action = merge(
                action,
                render_header_field(ui, project, open, *field, can_dismiss, forced),
            );
        }
        if let Some(picked) =
            fields::add_field_menu(ui, kind, &open.frontmatter.data, forced)
        {
            picked.reveal(&mut open.frontmatter.data);
            forced.insert(picked);
        }
        action
    })
}

fn render_header_field(
    ui: &mut egui::Ui,
    project: &Project,
    open: &mut OpenPage,
    field: fields::HeaderField,
    can_dismiss: bool,
    forced: &mut std::collections::BTreeSet<fields::HeaderField>,
) -> UiAction {
    let id = open.frontmatter.id;
    let mut action = UiAction::None;
    let mut dismiss = false;
    let dismiss_flag = can_dismiss.then_some(&mut dismiss);

    match (&mut open.frontmatter.data, field) {
        (PageData::Player(meta), fields::HeaderField::Nation) => {
            ui.horizontal(|ui| {
                fields::optional_link(ui, project, &[PageKind::Nation], "Nation", &mut meta.nation);
                if let Some(nation) = meta.nation.clone() {
                    if let Some(page) = project.resolve_title(&nation) {
                        if ui
                            .add(egui::Button::new("↗").frame(false).small())
                            .on_hover_text("Open nation")
                            .clicked()
                        {
                            action = UiAction::OpenPage(page);
                        }
                    }
                }
                if let Some(flag) = dismiss_flag {
                    if dismiss_clicked(ui) {
                        *flag = true;
                    }
                }
            });
        }
        (PageData::Player(meta), fields::HeaderField::Discord) => {
            ui.horizontal(|ui| {
                fields::optional_text(ui, "Discord", &mut meta.discord);
                if let Some(flag) = dismiss_flag {
                    if dismiss_clicked(ui) {
                        *flag = true;
                    }
                }
            });
        }
        (PageData::Player(meta), fields::HeaderField::MinecraftUsername) => {
            ui.horizontal(|ui| {
                fields::optional_text(ui, "Minecraft username", &mut meta.minecraft_username);
                if let Some(flag) = dismiss_flag {
                    if dismiss_clicked(ui) {
                        *flag = true;
                    }
                }
            });
        }
        (PageData::Player(meta), fields::HeaderField::MinecraftUuid) => {
            ui.horizontal(|ui| {
                fields::optional_text(ui, "Minecraft UUID", &mut meta.minecraft_uuid);
                if let Some(flag) = dismiss_flag {
                    if dismiss_clicked(ui) {
                        *flag = true;
                    }
                }
            });
        }
        (PageData::Player(meta), fields::HeaderField::DeathDay) => {
            ui.horizontal(|ui| {
                fields::optional_day_time(ui, "Death day", &mut meta.death, &mut meta.death_time);
                if let Some(flag) = dismiss_flag {
                    if dismiss_clicked(ui) {
                        *flag = true;
                    }
                }
            });
        }
        (PageData::Nation(meta), fields::HeaderField::Leaders) => {
            action = fields::string_list(
                ui,
                "leaders",
                "Leaders",
                &mut meta.leaders,
                project,
                &[PageKind::Player],
            );
        }
        (PageData::Nation(meta), fields::HeaderField::Location) => {
            fields::link_text(ui, project, &LOCATION_KINDS, "Location", &mut meta.location);
        }
        (PageData::Nation(meta), fields::HeaderField::FoundedDay) => {
            fields::default_day_time(
                ui,
                "Founded day",
                &mut meta.founded,
                &mut meta.founded_time,
                "unset",
            );
        }
        (PageData::Nation(meta), fields::HeaderField::MapColor) => {
            fields::nation_color(ui, id, meta);
        }
        (PageData::Event(meta), fields::HeaderField::Day) => {
            fields::default_day_time(ui, "Day", &mut meta.day, &mut meta.time, "unset");
        }
        (PageData::Event(meta), fields::HeaderField::EventType) => {
            fields::event_type(ui, &mut meta.event_type);
        }
        (PageData::Event(meta), fields::HeaderField::EventLocation) => {
            ui.horizontal(|ui| {
                fields::link_text(ui, project, &LOCATION_KINDS, "Location", &mut meta.location);
                if let Some(flag) = dismiss_flag {
                    if dismiss_clicked(ui) {
                        *flag = true;
                    }
                }
            });
        }
        (PageData::Event(meta), fields::HeaderField::EventNations) => {
            action = fields::string_list_dismissable(
                ui,
                "nations",
                "Nations",
                &mut meta.nations,
                project,
                &[PageKind::Nation],
                dismiss_flag,
            );
        }
        (PageData::Event(meta), fields::HeaderField::Participants) => {
            action = fields::string_list_dismissable(
                ui,
                "participants",
                "Participants",
                &mut meta.participants,
                project,
                &[PageKind::Player, PageKind::Nation],
                dismiss_flag,
            );
        }
        (PageData::Conflict(meta), fields::HeaderField::StartDay) => {
            fields::default_day_time(
                ui,
                "Start day",
                &mut meta.start,
                &mut meta.start_time,
                "unset",
            );
        }
        (PageData::Conflict(meta), fields::HeaderField::EndDay) => {
            fields::default_day_time(
                ui,
                "End day",
                &mut meta.end,
                &mut meta.end_time,
                "ongoing",
            );
        }
        (PageData::Conflict(meta), fields::HeaderField::ConflictGroups) => {
            action = fields::string_list_dismissable(
                ui,
                "groups",
                "Groups",
                &mut meta.groups,
                project,
                &[PageKind::Nation],
                dismiss_flag,
            );
        }
        (PageData::Conflict(meta), fields::HeaderField::Individuals) => {
            action = fields::string_list_dismissable(
                ui,
                "individuals",
                "Individuals",
                &mut meta.individuals,
                project,
                &[PageKind::Player],
                dismiss_flag,
            );
        }
        (PageData::Location(meta), fields::HeaderField::Groups) => {
            action = fields::string_list(
                ui,
                "groups",
                "Groups",
                &mut meta.groups,
                project,
                &[PageKind::Nation],
            );
        }
        _ => {}
    }

    if dismiss {
        field.clear(&mut open.frontmatter.data);
        forced.remove(&field);
    }
    action
}

fn dismiss_clicked(ui: &mut egui::Ui) -> bool {
    ui.add(egui::Button::new("×").frame(false).small())
        .on_hover_text("Remove field")
        .clicked()
}

fn nation_body(
    ui: &mut egui::Ui,
    project: &Project,
    open: &mut OpenPage,
    mode: &mut EditMode,
    nation_tab: &mut NationTab,
    cache: &mut CommonMarkCache,
    live_markdown: &mut LiveMarkdownState,
    show_blame: bool,
) -> UiAction {
    ui.horizontal(|ui| {
        if ui
            .selectable_label(*nation_tab == NationTab::Notes, "Notes")
            .clicked()
        {
            *nation_tab = NationTab::Notes;
        }
        if ui
            .selectable_label(*nation_tab == NationTab::Events, "Events")
            .clicked()
        {
            *nation_tab = NationTab::Events;
        }
        if ui
            .selectable_label(*nation_tab == NationTab::Relations, "Relations")
            .clicked()
        {
            *nation_tab = NationTab::Relations;
        }
        if ui
            .selectable_label(*nation_tab == NationTab::Members, "Members")
            .clicked()
        {
            *nation_tab = NationTab::Members;
        }
        if ui
            .selectable_label(*nation_tab == NationTab::Map, "Map")
            .clicked()
        {
            *nation_tab = NationTab::Map;
        }
    });
    match *nation_tab {
        NationTab::Notes => notes(ui, project, open, mode, cache, live_markdown, show_blame),
        NationTab::Events => nation_events(ui, project, &open.frontmatter.title),
        NationTab::Relations => nation_relations(ui, project, open),
        NationTab::Members => nation_members(ui, project, open.frontmatter.id),
        NationTab::Map => nation_maps(ui, project, open.frontmatter.id),
    }
}

/// Every player whose Nation field points at this nation.
fn nation_members(ui: &mut egui::Ui, project: &Project, nation: Uuid) -> UiAction {
    let mut action = UiAction::None;
    let members = project.members_of_nation(nation);
    if members.is_empty() {
        ui.label(
            egui::RichText::new(
                "No players list this nation. Set the Nation field on a player page.",
            )
            .weak(),
        );
        return action;
    }
    for member in members {
        ui.horizontal(|ui| {
            if ui.button(&member.frontmatter.title).clicked() {
                action = UiAction::OpenPage(member.frontmatter.id);
            }
            if let PageData::Player(meta) = &member.frontmatter.data {
                if meta.death.is_some() {
                    ui.label(egui::RichText::new("deceased").weak());
                }
            }
        });
    }
    action
}

/// Territory this nation holds on each map, with a shortcut to open the map.
fn nation_maps(ui: &mut egui::Ui, project: &Project, nation: Uuid) -> UiAction {
    let mut action = UiAction::None;
    if project.maps().is_empty() {
        ui.label(
            egui::RichText::new("No maps yet. Import one with Import under Maps in the tree.")
                .weak(),
        );
        return action;
    }
    for map in project.maps() {
        ui.horizontal(|ui| {
            if ui
                .button(&map.meta.name)
                .on_hover_text("Open map")
                .clicked()
            {
                action = UiAction::ShowMap(map.slug.clone());
            }
            match map.block_area.get(&nation) {
                Some(blocks) => {
                    ui.label(format_claim_area(*blocks));
                }
                None => {
                    ui.label(egui::RichText::new("no claims").weak());
                }
            }
        });
    }
    action
}

fn nation_events(ui: &mut egui::Ui, project: &Project, nation: &str) -> UiAction {
    let mut action = UiAction::None;
    if ui.button("New linked event").clicked() {
        action = UiAction::OpenDialog(Dialog::CreatePage {
            parent: Path::new(EVENTS_DIR).to_path_buf(),
            template: TemplateKind::Event,
            title: String::new(),
            linked_nation: Some(nation.to_owned()),
        });
    }
    for event in project.events_for_nation(nation) {
        ui.horizontal(|ui| {
            if ui.button(&event.frontmatter.title).clicked() {
                action = UiAction::OpenPage(event.frontmatter.id);
            }
            if let PageData::Event(meta) = &event.frontmatter.data {
                ui.label(meta.event_type.label());
            }
        });
    }
    action
}

fn nation_relations(ui: &mut egui::Ui, project: &Project, open: &mut OpenPage) -> UiAction {
    let Some(meta) = open.frontmatter.nation_mut() else {
        return UiAction::None;
    };
    fields::relations(ui, &mut meta.relations, project)
}

fn notes(
    ui: &mut egui::Ui,
    project: &Project,
    open: &mut OpenPage,
    mode: &mut EditMode,
    cache: &mut CommonMarkCache,
    live_markdown: &mut LiveMarkdownState,
    show_blame: bool,
) -> UiAction {
    mode_bar(ui, mode);
    let parent = parent_dir(project, &open.path);
    match *mode {
        EditMode::Edit => {
            text_edit(ui, &mut open.body);
            UiAction::None
        }
        EditMode::Preview => preview::show(ui, project, cache, &parent, &open.body),
        EditMode::Split => split_view(ui, project, cache, &parent, &mut open.body),
        EditMode::Live => {
            let blame = show_blame.then_some(BlamePaint {
                saved_body: open.saved_body.as_str(),
                spans: open.blame.as_slice(),
                local: project.meta.author.as_ref(),
            });
            live_markdown::show(ui, project, &parent, &mut open.body, live_markdown, blame)
        }
    }
}

fn mode_bar(ui: &mut egui::Ui, mode: &mut EditMode) {
    ui.horizontal(|ui| {
        for (value, label) in [
            (EditMode::Live, "Edit"),
            (EditMode::Edit, "Raw"),
            (EditMode::Split, "Split"),
            (EditMode::Preview, "Preview"),
        ] {
            if ui.selectable_label(*mode == value, label).clicked() {
                *mode = value;
            }
        }
    });
}

fn split_view(
    ui: &mut egui::Ui,
    project: &Project,
    cache: &mut CommonMarkCache,
    parent: &Path,
    body: &mut String,
) -> UiAction {
    let mut action = UiAction::None;
    ui.columns(2, |columns| {
        let (left, right) = columns.split_at_mut(1);
        text_edit(&mut left[0], body);
        action = preview::show(&mut right[0], project, cache, parent, body);
    });
    action
}

fn text_edit(ui: &mut egui::Ui, body: &mut String) {
    let fill = ui.visuals().panel_fill;
    ui.add(
        egui::TextEdit::multiline(body)
            .desired_width(f32::INFINITY)
            .desired_rows(18)
            .code_editor()
            .frame(
                egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(4, 2)),
            ),
    );
}

fn parent_dir(project: &Project, file: &Path) -> std::path::PathBuf {
    file.parent()
        .and_then(|parent| parent.strip_prefix(&project.root).ok())
        .unwrap_or(Path::new(""))
        .to_path_buf()
}

fn merge(current: UiAction, next: UiAction) -> UiAction {
    if matches!(current, UiAction::None) {
        next
    } else {
        current
    }
}

#[cfg(test)]
mod tests {
    use super::show;
    use crate::backend::{Frontmatter, Project};
    use crate::frontend::UiAction;
    use crate::frontend::live_markdown::LiveMarkdownState;
    use crate::frontend::session::{EditMode, NationTab, OpenPage};
    use egui_commonmark::CommonMarkCache;
    use uuid::Uuid;

    #[test]
    fn title_is_submitted_when_editing_ends_and_dropped_on_escape() {
        let dir = std::env::temp_dir().join(format!("mot-editor-{}", Uuid::new_v4()));
        let mut project = Project::create(&dir, "Campaign", None, crate::backend::test_author())
            .expect("project");
        let id = project
            .create_page(&dir, Frontmatter::note("Rome".to_owned()), "")
            .expect("page");
        let mut open = OpenPage::from_page(project.load_page(id).expect("load"));
        let ctx = egui::Context::default();
        let (mut mode, mut tab) = (EditMode::Live, NationTab::Notes);
        let (mut cache, mut live) = (CommonMarkCache::default(), LiveMarkdownState::default());
        let mut frame = |open: &mut OpenPage, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut action = UiAction::None;
            let _ = ctx.run_ui(input, |ui| {
                action = show(
                    ui, &project, open, &mut mode, &mut tab, &mut cache, &mut live, false,
                );
            });
            action
        };
        let click = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(100.0, 22.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let start_editing = |frame: &mut dyn FnMut(&mut OpenPage, Vec<egui::Event>) -> UiAction,
                             open: &mut OpenPage| {
            frame(open, vec![]);
            frame(
                open,
                vec![
                    egui::Event::PointerMoved(egui::pos2(100.0, 22.0)),
                    click(true),
                ],
            );
            frame(open, vec![click(false)]);
            frame(open, vec![egui::Event::Text("x".to_owned())]);
        };

        // Typing alone does not rename anything.
        start_editing(&mut frame, &mut open);
        assert_eq!(open.frontmatter.title, "Romex");
        assert!(matches!(frame(&mut open, vec![]), UiAction::None));
        // Enter ends the edit and asks for the rename.
        let action = frame(&mut open, vec![key(egui::Key::Enter)]);
        assert!(
            matches!(&action, UiAction::SubmitRenamePage { id: renamed, title } if *renamed == id && title == "Romex"),
            "got {action:?}"
        );

        // Escape throws the edit away.
        open.frontmatter.title = "Rome".to_owned();
        start_editing(&mut frame, &mut open);
        assert_ne!(open.frontmatter.title, "Rome");
        let action = frame(&mut open, vec![key(egui::Key::Escape)]);
        assert!(matches!(action, UiAction::None), "got {action:?}");
        assert_eq!(open.frontmatter.title, "Rome");
    }
}
