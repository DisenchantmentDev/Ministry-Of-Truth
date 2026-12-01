use uuid::Uuid;

use crate::backend::page::{Frontmatter, PageData, PageKind};

/// Why a page appears on the project timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineKind {
    Founding,
    ConflictStart,
    Event,
    ConflictEnd,
    Death,
}

impl TimelineKind {
    fn order(self) -> u8 {
        match self {
            Self::Founding => 0,
            Self::ConflictStart => 1,
            Self::Event => 2,
            Self::ConflictEnd => 3,
            Self::Death => 4,
        }
    }
}

/// One point on the project timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEntry {
    pub day: Option<i32>,
    /// Minutes into the day's session. `None` when no time was given.
    pub time: Option<u32>,
    pub kind: TimelineKind,
    pub page_id: Uuid,
    pub title: String,
    pub detail: String,
}

/// Format minutes into the session as `H:MM`.
pub(crate) fn format_time(minutes: u32) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// Events, nation foundings, conflict starts and ends, and recorded player deaths.
///
/// Rows sort by day, then by time of day (a row with no time counts as the
/// start of its day and comes first). Days start at 1; every day of 0 or less
/// is "pre event" and sorts as one block ahead of Day 1, whatever the number is. Events with no
/// day are kept and sort after every dated row.
pub(crate) fn collect_timeline<'a>(
    pages: impl IntoIterator<Item = &'a Frontmatter>,
) -> Vec<TimelineEntry> {
    let mut entries = Vec::new();
    for page in pages {
        match &page.data {
            PageData::Nation(meta) => {
                if let Some(day) = meta.founded {
                    entries.push(entry(
                        Some(day),
                        meta.founded_time,
                        TimelineKind::Founding,
                        page,
                        "Founded".to_owned(),
                    ));
                }
            }
            PageData::Player(meta) => {
                if let Some(day) = meta.death {
                    entries.push(entry(
                        Some(day),
                        meta.death_time,
                        TimelineKind::Death,
                        page,
                        "Died".to_owned(),
                    ));
                }
            }
            PageData::Event(meta) => {
                let detail = meta.event_type.label().to_owned();
                let time = meta.day.and(meta.time);
                entries.push(entry(meta.day, time, TimelineKind::Event, page, detail));
            }
            PageData::Conflict(meta) => {
                if let Some(day) = meta.start {
                    entries.push(entry(
                        Some(day),
                        meta.start_time,
                        TimelineKind::ConflictStart,
                        page,
                        "Conflict began".to_owned(),
                    ));
                }
                if let Some(day) = meta.end {
                    entries.push(entry(
                        Some(day),
                        meta.end_time,
                        TimelineKind::ConflictEnd,
                        page,
                        "Conflict ended".to_owned(),
                    ));
                }
            }
            PageData::Note(_) | PageData::Location(_) => {}
        }
    }
    entries.sort_by(|left, right| {
        left.day
            .is_none()
            .cmp(&right.day.is_none())
            .then(sort_day(left.day).cmp(&sort_day(right.day)))
            .then(left.time.unwrap_or(0).cmp(&right.time.unwrap_or(0)))
            .then(left.time.is_some().cmp(&right.time.is_some()))
            .then(left.kind.order().cmp(&right.kind.order()))
            .then(left.title.to_lowercase().cmp(&right.title.to_lowercase()))
    });
    entries
}

/// Day used for ordering: every pre-event day (0 or less) counts as the same one.
fn sort_day(day: Option<i32>) -> i32 {
    day.map_or(0, |day| day.max(0))
}

/// Whether a day lies after the project's current day, so it is planned rather
/// than done. Undated entries and projects without a current day have nothing
/// planned. Every pre-event day (0 or less) counts as before any current day.
pub(crate) fn is_planned(day: Option<i32>, current_day: Option<i32>) -> bool {
    match (day, current_day) {
        (Some(day), Some(current)) => sort_day(Some(day)) > sort_day(Some(current)),
        _ => false,
    }
}

fn entry(
    day: Option<i32>,
    time: Option<u32>,
    kind: TimelineKind,
    page: &Frontmatter,
    detail: String,
) -> TimelineEntry {
    debug_assert_ne!(page.kind(), PageKind::Note);
    TimelineEntry {
        day,
        time: day.and(time),
        kind,
        page_id: page.id,
        title: page.title.clone(),
        detail,
    }
}

/// A moment on the timeline: a day and an optional time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimePoint {
    pub day: i32,
    pub time: Option<u32>,
}

/// One display row of the vertical timeline, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineRow {
    /// Heading for a day that has entries.
    DayHeader(i32),
    /// Quiet stretch between two dated days that are more than one day apart.
    /// Holds the number of days between them.
    Gap(u32),
    /// Heading for the block of entries on day 0 or earlier, which all count as
    /// happening before the event.
    PreEventHeader,
    /// Heading for the entries that have no day.
    UndatedHeader,
    /// An entry, by index into [`TimelineLayout::entries`].
    Entry(usize),
}

/// A conflict drawn as a bar between two rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictSpan {
    pub page_id: Uuid,
    pub title: String,
    /// Row where the bar begins.
    pub start_row: usize,
    /// Row where the bar ends (inclusive).
    pub end_row: usize,
    /// The conflict has no start; the bar runs in from the top.
    pub open_start: bool,
    /// The conflict has no end; the bar runs on to the last dated row.
    pub open_end: bool,
    /// Column the bar is drawn in. Overlapping conflicts get different lanes.
    pub lane: usize,
    pub start: Option<TimePoint>,
    pub end: Option<TimePoint>,
}

/// Everything the timeline view needs to draw.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineLayout {
    pub entries: Vec<TimelineEntry>,
    pub rows: Vec<TimelineRow>,
    pub spans: Vec<ConflictSpan>,
    pub lane_count: usize,
    /// First row that is planned (after the current day). Every row from here
    /// down to the undated block is planned. `None` when nothing is planned.
    pub planned_row: Option<usize>,
}

/// Turn sorted entries into display rows and conflict bars.
///
/// `entries` must come from [`collect_timeline`] so they are already sorted.
pub(crate) fn layout_timeline(
    entries: Vec<TimelineEntry>,
    current_day: Option<i32>,
) -> TimelineLayout {
    let (rows, entry_rows, last_dated_row) = build_rows(&entries);
    let mut spans = build_spans(&entries, &entry_rows, last_dated_row);
    let lane_count = assign_lanes(&mut spans);
    let planned_row = rows.iter().position(
        |row| matches!(row, TimelineRow::DayHeader(day) if is_planned(Some(*day), current_day)),
    );
    TimelineLayout {
        entries,
        rows,
        spans,
        lane_count,
        planned_row,
    }
}

/// Rows plus, for each entry, the row it sits on and the last dated row.
fn build_rows(entries: &[TimelineEntry]) -> (Vec<TimelineRow>, Vec<usize>, usize) {
    let mut rows = Vec::new();
    let mut entry_rows = Vec::with_capacity(entries.len());
    let mut last_dated_row = 0;
    let mut current_day: Option<i32> = None;
    let mut in_undated = false;
    let mut in_pre_event = false;
    for (index, entry) in entries.iter().enumerate() {
        match entry.day {
            Some(day) if day <= 0 => {
                if !in_pre_event {
                    rows.push(TimelineRow::PreEventHeader);
                    in_pre_event = true;
                }
            }
            Some(day) if current_day != Some(day) => {
                if let Some(previous) = current_day {
                    let gap = i64::from(day) - i64::from(previous);
                    if gap > 1 {
                        rows.push(TimelineRow::Gap(u32::try_from(gap).unwrap_or(u32::MAX)));
                    }
                }
                rows.push(TimelineRow::DayHeader(day));
                current_day = Some(day);
            }
            None if !in_undated => {
                rows.push(TimelineRow::UndatedHeader);
                in_undated = true;
            }
            _ => {}
        }
        entry_rows.push(rows.len());
        rows.push(TimelineRow::Entry(index));
        if entry.day.is_some() {
            last_dated_row = rows.len() - 1;
        }
    }
    (rows, entry_rows, last_dated_row)
}

fn build_spans(
    entries: &[TimelineEntry],
    entry_rows: &[usize],
    last_dated_row: usize,
) -> Vec<ConflictSpan> {
    struct Ends {
        title: String,
        start: Option<(usize, TimePoint)>,
        end: Option<(usize, TimePoint)>,
    }
    let mut conflicts: Vec<(Uuid, Ends)> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let (Some(day), true) = (
            entry.day,
            matches!(
                entry.kind,
                TimelineKind::ConflictStart | TimelineKind::ConflictEnd
            ),
        ) else {
            continue;
        };
        let slot = if let Some(slot) = conflicts.iter().position(|(id, _)| *id == entry.page_id) {
            slot
        } else {
            conflicts.push((
                entry.page_id,
                Ends {
                    title: entry.title.clone(),
                    start: None,
                    end: None,
                },
            ));
            conflicts.len() - 1
        };
        let point = (
            entry_rows[index],
            TimePoint {
                day,
                time: entry.time,
            },
        );
        if entry.kind == TimelineKind::ConflictStart {
            conflicts[slot].1.start = Some(point);
        } else {
            conflicts[slot].1.end = Some(point);
        }
    }

    let mut spans: Vec<ConflictSpan> = conflicts
        .into_iter()
        .map(|(page_id, ends)| {
            let start_row = ends.start.map_or(0, |(row, _)| row);
            let end_row = ends.end.map_or(last_dated_row, |(row, _)| row);
            ConflictSpan {
                page_id,
                title: ends.title,
                start_row,
                end_row: end_row.max(start_row),
                open_start: ends.start.is_none(),
                open_end: ends.end.is_none(),
                lane: 0,
                start: ends.start.map(|(_, point)| point),
                end: ends.end.map(|(_, point)| point),
            }
        })
        .collect();
    spans.sort_by(|left, right| {
        left.start_row
            .cmp(&right.start_row)
            .then(left.end_row.cmp(&right.end_row))
            .then(left.title.to_lowercase().cmp(&right.title.to_lowercase()))
    });
    spans
}

/// Greedy interval coloring. Returns the number of lanes used.
fn assign_lanes(spans: &mut [ConflictSpan]) -> usize {
    let mut lane_ends: Vec<usize> = Vec::new();
    for span in spans {
        let free = lane_ends.iter().position(|end| *end < span.start_row);
        let lane = free.unwrap_or(lane_ends.len());
        if lane == lane_ends.len() {
            lane_ends.push(span.end_row);
        } else {
            lane_ends[lane] = span.end_row;
        }
        span.lane = lane;
    }
    lane_ends.len()
}

#[cfg(test)]
mod tests {
    use super::{
        collect_timeline, format_time, layout_timeline, TimelineKind, TimelineRow,
    };
    use crate::backend::event::EventType;
    use crate::backend::page::Frontmatter;

    fn event(title: &str, day: Option<i32>, time: Option<u32>) -> Frontmatter {
        let mut page = Frontmatter::event(title.to_owned(), EventType::Other);
        let meta = page.event_mut().expect("event");
        meta.day = day;
        meta.time = time;
        page
    }

    fn conflict(
        title: &str,
        start: Option<(i32, Option<u32>)>,
        end: Option<(i32, Option<u32>)>,
    ) -> Frontmatter {
        let mut page = Frontmatter::conflict(title.to_owned());
        let meta = page.conflict_mut().expect("conflict");
        meta.start = start.map(|(day, _)| day);
        meta.start_time = start.and_then(|(_, time)| time);
        meta.end = end.map(|(day, _)| day);
        meta.end_time = end.and_then(|(_, time)| time);
        page
    }

    fn titles(pages: &[&Frontmatter]) -> Vec<String> {
        collect_timeline(pages.iter().copied())
            .into_iter()
            .map(|entry| entry.title)
            .collect()
    }

    #[test]
    fn timeline_keeps_foundings_events_and_deaths() {
        let mut early = Frontmatter::nation("Early".to_owned());
        early.nation_mut().expect("nation").founded = Some(-10);

        let mut rome = Frontmatter::nation("Rome".to_owned());
        rome.nation_mut().expect("nation").founded = Some(1);

        let mut battle = Frontmatter::event("Skirmish".to_owned(), EventType::Battle);
        battle.event_mut().expect("event").day = Some(1);

        let mut undated = Frontmatter::event("Rumor".to_owned(), EventType::Other);
        undated.event_mut().expect("event").day = None;

        let mut caesar = Frontmatter::player("Caesar".to_owned());
        caesar.player_mut().expect("player").death = Some(1);

        let brutus = Frontmatter::player("Brutus".to_owned());

        let entries = collect_timeline([&early, &rome, &battle, &undated, &caesar, &brutus]);
        let titles: Vec<&str> = entries.iter().map(|entry| entry.title.as_str()).collect();
        assert_eq!(titles, vec!["Early", "Rome", "Skirmish", "Caesar", "Rumor"]);
        assert!(entries.iter().all(|entry| entry.title != "Brutus"));
    }

    #[test]
    fn entries_sort_by_time_within_a_day_with_untimed_first() {
        let late = event("Late", Some(2), Some(120));
        let early = event("Early", Some(2), Some(30));
        let untimed = event("Untimed", Some(2), None);
        let next_day = event("Next day", Some(3), Some(0));
        let undated = event("Undated", None, Some(5));
        assert_eq!(
            titles(&[&next_day, &late, &undated, &early, &untimed]),
            vec!["Untimed", "Early", "Late", "Next day", "Undated"]
        );
    }

    #[test]
    fn days_of_zero_or_less_form_one_pre_event_block_ignoring_the_value() {
        let far = event("Zeta", Some(-500), Some(30));
        let near = event("Alpha", Some(-1), Some(90));
        let also_near = event("Beta", Some(-1), Some(30));
        let zero = event("Zero", Some(0), Some(60));
        let day_one = event("Day one", Some(1), None);
        let entries = collect_timeline([&day_one, &zero, &near, &far, &also_near]);
        let titles: Vec<&str> = entries.iter().map(|entry| entry.title.as_str()).collect();
        // Sorted by time, then title; -500, -1 and 0 are the same block.
        assert_eq!(titles, vec!["Beta", "Zeta", "Zero", "Alpha", "Day one"]);

        let layout = layout_timeline(entries, None);
        assert_eq!(
            layout.rows,
            vec![
                TimelineRow::PreEventHeader,
                TimelineRow::Entry(0),
                TimelineRow::Entry(1),
                TimelineRow::Entry(2),
                TimelineRow::Entry(3),
                TimelineRow::DayHeader(1),
                TimelineRow::Entry(4),
            ]
        );
    }

    #[test]
    fn time_without_a_day_is_ignored() {
        let page = event("Floating", None, Some(45));
        let entries = collect_timeline([&page]);
        assert_eq!(entries[0].time, None);
    }

    #[test]
    fn layout_adds_day_headers_gaps_and_undated_header() {
        let first = event("First", Some(1), Some(0));
        let same_day = event("Same day", Some(1), Some(60));
        let next = event("Next", Some(2), None);
        let far = event("Far", Some(10), None);
        let undated = event("Undated", None, None);
        let entries = collect_timeline([&first, &same_day, &next, &far, &undated]);
        let layout = layout_timeline(entries, None);
        assert_eq!(
            layout.rows,
            vec![
                TimelineRow::DayHeader(1),
                TimelineRow::Entry(0),
                TimelineRow::Entry(1),
                TimelineRow::DayHeader(2),
                TimelineRow::Entry(2),
                TimelineRow::Gap(8),
                TimelineRow::DayHeader(10),
                TimelineRow::Entry(3),
                TimelineRow::UndatedHeader,
                TimelineRow::Entry(4),
            ]
        );
    }

    #[test]
    fn conflict_span_connects_its_start_and_end_rows() {
        let war = conflict("War", Some((1, Some(0))), Some((3, Some(60))));
        let battle = event("Battle", Some(2), None);
        let layout = layout_timeline(collect_timeline([&war, &battle]), None);
        assert_eq!(layout.spans.len(), 1);
        let span = &layout.spans[0];
        assert!(!span.open_start && !span.open_end);
        assert_eq!(layout.rows[span.start_row], TimelineRow::Entry(0));
        let TimelineRow::Entry(last) = layout.rows[span.end_row] else {
            panic!("span should end on an entry row");
        };
        assert_eq!(layout.entries[last].kind, TimelineKind::ConflictEnd);
    }

    #[test]
    fn ongoing_conflict_runs_to_the_last_dated_row() {
        let cold = conflict("Cold war", Some((1, None)), None);
        let battle = event("Battle", Some(5), None);
        let undated = event("Rumor", None, None);
        let layout = layout_timeline(collect_timeline([&cold, &battle, &undated]), None);
        let span = &layout.spans[0];
        assert!(span.open_end && !span.open_start);
        let last_dated = layout
            .rows
            .iter()
            .rposition(|row| matches!(row, TimelineRow::Entry(index) if layout.entries[*index].day.is_some()))
            .expect("dated row");
        assert_eq!(span.end_row, last_dated);
    }

    #[test]
    fn conflict_without_a_start_begins_at_the_top() {
        let fading = conflict("Fading", None, Some((4, None)));
        let early = event("Early", Some(1), None);
        let layout = layout_timeline(collect_timeline([&fading, &early]), None);
        let span = &layout.spans[0];
        assert!(span.open_start && !span.open_end);
        assert_eq!(span.start_row, 0);
    }

    #[test]
    fn conflict_with_no_days_has_no_span() {
        let nothing = conflict("Nothing", None, None);
        let layout = layout_timeline(collect_timeline([&nothing]), None);
        assert!(layout.spans.is_empty());
        assert_eq!(layout.lane_count, 0);
    }

    #[test]
    fn overlapping_conflicts_use_separate_lanes_and_others_reuse_them() {
        let first = conflict("First", Some((1, None)), Some((5, None)));
        let second = conflict("Second", Some((3, None)), Some((8, None)));
        let third = conflict("Third", Some((10, None)), Some((12, None)));
        let layout = layout_timeline(collect_timeline([&first, &second, &third]), None);
        let lane_of = |title: &str| {
            layout
                .spans
                .iter()
                .find(|span| span.title == title)
                .expect("span")
                .lane
        };
        assert_ne!(lane_of("First"), lane_of("Second"));
        assert_eq!(lane_of("Third"), lane_of("First"));
        assert_eq!(layout.lane_count, 2);
    }

    #[test]
    fn days_after_the_current_day_are_planned() {
        use super::is_planned;
        assert!(is_planned(Some(6), Some(5)));
        assert!(!is_planned(Some(5), Some(5)));
        assert!(!is_planned(Some(1), Some(5)));
        assert!(!is_planned(None, Some(5)));
        assert!(!is_planned(Some(6), None));
        // Pre-event days are always in the past, and everything from day 1 on is
        // planned while the current day is still pre-event.
        assert!(!is_planned(Some(-3), Some(-10)));
        assert!(is_planned(Some(1), Some(-10)));
        assert!(!is_planned(Some(0), Some(0)));
    }

    #[test]
    fn planned_row_is_the_first_day_header_after_the_current_day() {
        let past = event("Past", Some(1), None);
        let today = event("Today", Some(3), None);
        let later = event("Later", Some(5), None);
        let undated = event("Undated", None, None);
        let entries = collect_timeline([&past, &today, &later, &undated]);

        let layout = layout_timeline(entries.clone(), Some(3));
        let row = layout.planned_row.expect("planned row");
        assert_eq!(layout.rows[row], TimelineRow::DayHeader(5));

        assert_eq!(layout_timeline(entries.clone(), Some(5)).planned_row, None);
        assert_eq!(layout_timeline(entries, None).planned_row, None);
    }

    #[test]
    fn times_format_as_hours_and_minutes() {
        assert_eq!(format_time(0), "0:00");
        assert_eq!(format_time(60), "1:00");
        assert_eq!(format_time(95), "1:35");
        assert_eq!(format_time(605), "10:05");
    }
}
