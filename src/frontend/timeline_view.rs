use chrono::{Days, NaiveDate};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, vec2};

use crate::backend::{
    collect_timeline, derived_color, format_time, is_planned, layout_timeline, ConflictSpan,
    Project, TimePoint, TimelineEntry, TimelineKind, TimelineLayout, TimelineRow,
};
use crate::frontend::layout::{centered_column, CONTENT_WIDTH};
use crate::frontend::UiAction;

/// Height of a row holding an entry.
const ENTRY_HEIGHT: f32 = 30.0;
/// Height of a day heading row.
const HEADER_HEIGHT: f32 = 42.0;
/// Height of the "N days later" break.
const GAP_HEIGHT: f32 = 30.0;
/// Width of the column showing each entry's time of day.
const GUTTER_WIDTH: f32 = 52.0;
/// Width of one conflict lane.
const LANE_WIDTH: f32 = 20.0;
/// Space between the conflict lanes and the axis, and between the axis and the labels.
const AXIS_PADDING: f32 = 16.0;
/// Radius of an entry's dot on the axis.
const DOT_RADIUS: f32 = 5.0;
/// Length over which an open-ended conflict bar fades out.
const FADE_LENGTH: f32 = 28.0;
/// How much of its color a planned (not yet happened) item keeps.
const PLANNED_STRENGTH: f32 = 0.45;
/// Dash and gap lengths for planned outlines.
const DASH: f32 = 4.0;
const DASH_GAP: f32 = 4.0;

pub(crate) fn show(ui: &mut egui::Ui, project: &Project) -> UiAction {
    let entries = collect_timeline(project.pages().iter().map(|page| &page.frontmatter));
    let layout = layout_timeline(entries, project.current_day());
    egui::ScrollArea::vertical()
        .id_salt("timeline_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            centered_column(ui, CONTENT_WIDTH, |ui| body(ui, project, &layout))
        })
        .inner
}

fn body(ui: &mut egui::Ui, project: &Project, layout: &TimelineLayout) -> UiAction {
    ui.heading(format!("Timeline — {}", project.meta.name));
    let start_date = project.meta.start_date;
    let current_day = project.current_day();
    let mut notes = Vec::new();
    if let Some(date) = start_date {
        notes.push(format!("Day 1 is {date}"));
    }
    if let Some(day) = current_day {
        notes.push(format!("Current day: {}", format_day(start_date, Some(day))));
    }
    if !notes.is_empty() {
        ui.label(egui::RichText::new(notes.join("  ·  ")).weak());
    }
    ui.separator();
    if layout.entries.is_empty() {
        ui.label(egui::RichText::new("No timeline entries yet.").weak());
        return UiAction::None;
    }
    let geometry = Geometry::new(ui, layout);
    let mut action = UiAction::None;
    paint_axis(ui, &geometry, layout);
    paint_spans(ui, &geometry, layout, start_date, &mut action);
    paint_rows(ui, &geometry, layout, start_date, current_day, &mut action);
    action
}

/// Where everything sits inside the timeline canvas.
struct Geometry {
    canvas: Rect,
    /// Top of each row, relative to the canvas.
    tops: Vec<f32>,
    heights: Vec<f32>,
    /// Left edge of the conflict lanes.
    lanes_left: f32,
    axis_x: f32,
    label_left: f32,
    /// Vertical position where planned content starts, if anything is planned.
    planned_top: Option<f32>,
}

impl Geometry {
    fn new(ui: &mut egui::Ui, layout: &TimelineLayout) -> Self {
        let mut tops = Vec::with_capacity(layout.rows.len());
        let mut heights = Vec::with_capacity(layout.rows.len());
        let mut y = 0.0;
        for row in &layout.rows {
            let height = match row {
                TimelineRow::DayHeader(_)
                | TimelineRow::PreEventHeader
                | TimelineRow::UndatedHeader => HEADER_HEIGHT,
                TimelineRow::Gap(_) => GAP_HEIGHT,
                TimelineRow::Entry(_) => ENTRY_HEIGHT,
            };
            tops.push(y);
            heights.push(height);
            y += height;
        }
        let size = vec2(ui.available_width(), y + 12.0);
        let (canvas, _) = ui.allocate_exact_size(size, Sense::hover());
        let lanes_left = canvas.left() + GUTTER_WIDTH;
        let lanes_width = layout.lane_count as f32 * LANE_WIDTH;
        let axis_x = lanes_left + lanes_width + AXIS_PADDING;
        let planned_top = layout.planned_row.map(|row| canvas.top() + tops[row]);
        Self {
            canvas,
            tops,
            heights,
            lanes_left,
            axis_x,
            label_left: axis_x + AXIS_PADDING,
            planned_top,
        }
    }

    fn row_rect(&self, row: usize) -> Rect {
        let top = self.canvas.top() + self.tops[row];
        Rect::from_min_max(
            Pos2::new(self.canvas.left(), top),
            Pos2::new(self.canvas.right(), top + self.heights[row]),
        )
    }

    fn row_center_y(&self, row: usize) -> f32 {
        self.row_rect(row).center().y
    }
}

fn kind_color(kind: TimelineKind, entry: &TimelineEntry) -> Color32 {
    match kind {
        TimelineKind::Founding => Color32::from_rgb(80, 180, 110),
        TimelineKind::Event => Color32::from_rgb(90, 150, 230),
        TimelineKind::Death => Color32::from_rgb(200, 90, 90),
        TimelineKind::ConflictStart | TimelineKind::ConflictEnd => conflict_color(entry.page_id),
    }
}

fn conflict_color(id: uuid::Uuid) -> Color32 {
    let [red, green, blue] = derived_color(id);
    Color32::from_rgb(red, green, blue)
}

/// The vertical line down the middle: solid across days, dashed across breaks.
fn paint_axis(ui: &egui::Ui, geometry: &Geometry, layout: &TimelineLayout) {
    let painter = ui.painter_at(ui.clip_rect());
    let stroke = Stroke::new(2.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
    let clip = ui.clip_rect();
    let mut in_undated = false;
    for (index, row) in layout.rows.iter().enumerate() {
        if matches!(row, TimelineRow::UndatedHeader) {
            in_undated = true;
        }
        let rect = geometry.row_rect(index);
        if in_undated || !rect.intersects(clip) {
            continue;
        }
        let from = Pos2::new(geometry.axis_x, rect.top());
        let to = Pos2::new(geometry.axis_x, rect.bottom());
        let planned = layout.planned_row.is_some_and(|first| index >= first);
        if planned {
            let faded = Stroke::new(stroke.width, stroke.color.gamma_multiply(PLANNED_STRENGTH + 0.2));
            painter.extend(Shape::dashed_line(&[from, to], faded, DASH, DASH_GAP));
        } else if matches!(row, TimelineRow::Gap(_)) {
            painter.extend(Shape::dashed_line(&[from, to], stroke, 4.0, 5.0));
        } else {
            painter.line_segment([from, to], stroke);
        }
    }
}

fn paint_spans(
    ui: &egui::Ui,
    geometry: &Geometry,
    layout: &TimelineLayout,
    start_date: Option<NaiveDate>,
    action: &mut UiAction,
) {
    let clip = ui.clip_rect();
    let painter = ui.painter_at(clip);
    for (index, span) in layout.spans.iter().enumerate() {
        let bar = span_rect(geometry, span);
        if !bar.expand(FADE_LENGTH).intersects(clip) {
            continue;
        }
        let color = conflict_color(span.page_id);
        // Above the current day the bar is drawn as normal; below it, as planned.
        let (done, planned) = split_clip(clip, geometry.planned_top);
        if let Some(done) = done {
            paint_bar(&painter.with_clip_rect(done), bar, color, span, false);
        }
        if let Some(planned) = planned {
            paint_bar(&painter.with_clip_rect(planned), bar, color, span, true);
        }
        let response = ui
            .interact(bar, ui.id().with(("timeline_span", index)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(span_description(span, start_date));
        if response.clicked() {
            *action = UiAction::OpenPage(span.page_id);
        }
    }
}

fn span_rect(geometry: &Geometry, span: &ConflictSpan) -> Rect {
    let top = if span.open_start {
        geometry.canvas.top() + geometry.tops[span.start_row]
    } else {
        geometry.row_center_y(span.start_row) - DOT_RADIUS
    };
    let bottom = if span.open_end {
        geometry.row_rect(span.end_row).bottom()
    } else {
        geometry.row_center_y(span.end_row) + DOT_RADIUS
    };
    let left = geometry.lanes_left + span.lane as f32 * LANE_WIDTH + 4.0;
    Rect::from_min_max(
        Pos2::new(left, top),
        Pos2::new(left + LANE_WIDTH - 8.0, bottom.max(top + 2.0 * DOT_RADIUS)),
    )
}

/// Split `clip` at `boundary` into the part above (done) and below (planned).
/// Without a boundary everything is done. Empty parts are `None`.
fn split_clip(clip: Rect, boundary: Option<f32>) -> (Option<Rect>, Option<Rect>) {
    let Some(boundary) = boundary else {
        return (Some(clip), None);
    };
    let part = |min_y: f32, max_y: f32| {
        let rect = Rect::from_min_max(
            Pos2::new(clip.min.x, min_y.max(clip.min.y)),
            Pos2::new(clip.max.x, max_y.min(clip.max.y)),
        );
        (rect.height() > 0.0 && rect.width() > 0.0).then_some(rect)
    };
    (part(f32::MIN, boundary), part(boundary, f32::MAX))
}

/// Draw the bar. Open ends fade out to show the conflict carries on. A planned
/// bar is translucent with a dashed outline instead of a solid fill.
fn paint_bar(
    painter: &egui::Painter,
    bar: Rect,
    color: Color32,
    span: &ConflictSpan,
    planned: bool,
) {
    let strength = if planned { PLANNED_STRENGTH * 0.5 } else { 0.75 };
    let fill = color.gamma_multiply(strength);
    let fade = FADE_LENGTH.min(bar.height() / 2.0);
    let mut solid = bar;
    if span.open_start {
        solid.min.y += fade;
    }
    if span.open_end {
        solid.max.y -= fade;
    }
    let radius = 4;
    let rounding = CornerRadius {
        nw: if span.open_start { 0 } else { radius },
        ne: if span.open_start { 0 } else { radius },
        sw: if span.open_end { 0 } else { radius },
        se: if span.open_end { 0 } else { radius },
    };
    painter.rect_filled(solid, rounding, fill);
    if span.open_start {
        let rect = Rect::from_min_max(bar.min, Pos2::new(bar.max.x, bar.min.y + fade));
        painter.add(fade_mesh(rect, Color32::TRANSPARENT, fill));
    }
    if span.open_end {
        let rect = Rect::from_min_max(Pos2::new(bar.min.x, bar.max.y - fade), bar.max);
        painter.add(fade_mesh(rect, fill, Color32::TRANSPARENT));
    }
    if planned {
        let stroke = Stroke::new(1.5, color.gamma_multiply(0.8));
        let sides = [
            [solid.left_top(), solid.left_bottom()],
            [solid.right_top(), solid.right_bottom()],
        ];
        for side in sides {
            painter.extend(Shape::dashed_line(&side, stroke, DASH, DASH_GAP));
        }
        if !span.open_start {
            let edge = [solid.left_top(), solid.right_top()];
            painter.extend(Shape::dashed_line(&edge, stroke, DASH, DASH_GAP));
        }
        if !span.open_end {
            let edge = [solid.left_bottom(), solid.right_bottom()];
            painter.extend(Shape::dashed_line(&edge, stroke, DASH, DASH_GAP));
        }
    }
}

/// A rectangle shaded from `top` to `bottom`.
fn fade_mesh(rect: Rect, top: Color32, bottom: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    Shape::mesh(mesh)
}

fn span_description(span: &ConflictSpan, start_date: Option<NaiveDate>) -> String {
    let start = span
        .start
        .map_or_else(|| "an unknown start".to_owned(), |point| describe_point(start_date, point));
    let end = span
        .end
        .map_or_else(|| "ongoing".to_owned(), |point| describe_point(start_date, point));
    format!("{}\n{start} → {end}", span.title)
}

fn describe_point(start_date: Option<NaiveDate>, point: TimePoint) -> String {
    let day = format_day(start_date, Some(point.day));
    match point.time {
        Some(time) => format!("{day} at {}", format_time(time)),
        None => day,
    }
}

fn paint_rows(
    ui: &egui::Ui,
    geometry: &Geometry,
    layout: &TimelineLayout,
    start_date: Option<NaiveDate>,
    current_day: Option<i32>,
    action: &mut UiAction,
) {
    let clip = ui.clip_rect();
    let painter = ui.painter_at(clip);
    for (index, row) in layout.rows.iter().enumerate() {
        let rect = geometry.row_rect(index);
        if !rect.intersects(clip) {
            continue;
        }
        match *row {
            TimelineRow::DayHeader(day) => {
                let text = format_day(start_date, Some(day));
                let planned = is_planned(Some(day), current_day);
                if layout.planned_row == Some(index) {
                    paint_planned_divider(ui, &painter, geometry, rect);
                }
                paint_heading(ui, &painter, geometry, rect, &text, true, planned);
            }
            TimelineRow::PreEventHeader => {
                paint_heading(ui, &painter, geometry, rect, "Pre event", true, false);
            }
            TimelineRow::UndatedHeader => {
                paint_heading(ui, &painter, geometry, rect, "Undated", false, false);
            }
            TimelineRow::Gap(days) => {
                let text = format!("{days} days later");
                painter.text(
                    Pos2::new(geometry.label_left, rect.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(13.0),
                    ui.visuals().weak_text_color(),
                );
            }
            TimelineRow::Entry(entry_index) => {
                let entry = &layout.entries[entry_index];
                let planned = is_planned(entry.day, current_day);
                paint_entry(ui, &painter, geometry, rect, entry, entry_index, planned, action);
            }
        }
    }
}

/// A dashed line and label across the top of the first planned day.
fn paint_planned_divider(ui: &egui::Ui, painter: &egui::Painter, geometry: &Geometry, rect: Rect) {
    let y = rect.top() + 7.0;
    let color = ui.visuals().weak_text_color();
    painter.text(
        Pos2::new(geometry.label_left, y),
        Align2::LEFT_CENTER,
        "Planned",
        FontId::proportional(11.0),
        color,
    );
    let from = Pos2::new(geometry.label_left + 52.0, y);
    let to = Pos2::new(rect.right(), y);
    painter.extend(Shape::dashed_line(
        &[from, to],
        Stroke::new(1.0, color.gamma_multiply(0.6)),
        DASH,
        DASH_GAP,
    ));
}

fn paint_heading(
    ui: &egui::Ui,
    painter: &egui::Painter,
    geometry: &Geometry,
    rect: Rect,
    text: &str,
    marker: bool,
    planned: bool,
) {
    let y = rect.bottom() - HEADER_HEIGHT / 2.0 + 6.0;
    let fade = if planned { PLANNED_STRENGTH + 0.2 } else { 1.0 };
    if marker {
        let center = Pos2::new(geometry.axis_x, y);
        let ring = ui.visuals().text_color().gamma_multiply(fade);
        if planned {
            painter.extend(dashed_circle(center, DOT_RADIUS + 1.0, Stroke::new(2.0, ring)));
        } else {
            painter.circle_filled(center, DOT_RADIUS + 2.0, ring);
            painter.circle_filled(center, DOT_RADIUS - 2.0, ui.visuals().extreme_bg_color);
        }
    }
    painter.text(
        Pos2::new(geometry.label_left, y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(18.0),
        ui.visuals().strong_text_color().gamma_multiply(fade),
    );
}

/// A circle outline made of dashes.
fn dashed_circle(center: Pos2, radius: f32, stroke: Stroke) -> Vec<Shape> {
    const STEPS: usize = 24;
    let points: Vec<Pos2> = (0..=STEPS)
        .map(|step| {
            let angle = step as f32 / STEPS as f32 * std::f32::consts::TAU;
            center + radius * vec2(angle.cos(), angle.sin())
        })
        .collect();
    Shape::dashed_line(&points, stroke, 2.5, 2.5)
}

/// A rectangle outline made of dashes.
fn dashed_rect(rect: Rect, stroke: Stroke) -> Vec<Shape> {
    let points = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    Shape::dashed_line(&points, stroke, DASH, DASH_GAP)
}

#[allow(clippy::too_many_arguments)]
fn paint_entry(
    ui: &egui::Ui,
    painter: &egui::Painter,
    geometry: &Geometry,
    rect: Rect,
    entry: &TimelineEntry,
    entry_index: usize,
    planned: bool,
    action: &mut UiAction,
) {
    let center_y = rect.center().y;
    // Planned entries keep only part of their color and trade solid shapes for dashed ones.
    let fade = if planned { PLANNED_STRENGTH } else { 1.0 };
    let visuals = ui.visuals();
    let text_color = visuals.text_color().gamma_multiply(if planned { 0.65 } else { 1.0 });
    let weak_color = visuals.weak_text_color().gamma_multiply(if planned { 0.8 } else { 1.0 });
    if let Some(time) = entry.time {
        painter.text(
            Pos2::new(geometry.lanes_left - 8.0, center_y),
            Align2::RIGHT_CENTER,
            format_time(time),
            FontId::monospace(12.0),
            weak_color,
        );
    }

    let color = kind_color(entry.kind, entry).gamma_multiply(fade);
    let dot = Pos2::new(geometry.axis_x, center_y);
    let connector = [dot, Pos2::new(geometry.label_left - 4.0, center_y)];
    let connector_stroke = Stroke::new(1.0, color.gamma_multiply(0.6));
    if planned {
        painter.extend(dashed_circle(dot, DOT_RADIUS, Stroke::new(2.0, color)));
        painter.extend(Shape::dashed_line(&connector, connector_stroke, 3.0, 3.0));
    } else {
        if entry.day.is_some() {
            painter.circle_filled(dot, DOT_RADIUS, color);
        } else {
            painter.circle_stroke(dot, DOT_RADIUS, Stroke::new(2.0, color));
        }
        painter.line_segment(connector, connector_stroke);
    }

    let card = Rect::from_min_max(
        Pos2::new(geometry.label_left, rect.top() + 2.0),
        Pos2::new(rect.right(), rect.bottom() - 2.0),
    );
    let response = ui
        .interact(card, ui.id().with(("timeline_entry", entry_index)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if planned {
        if response.hovered() {
            painter.rect_filled(card, 5, visuals.widgets.hovered.bg_fill.gamma_multiply(0.5));
        }
        painter.extend(dashed_rect(card, Stroke::new(1.0, color.gamma_multiply(1.4))));
        let accent = [card.left_top(), card.left_bottom()];
        painter.extend(Shape::dashed_line(&accent, Stroke::new(3.0, color), 4.0, 3.0));
    } else {
        let fill = if response.hovered() {
            visuals.widgets.hovered.bg_fill
        } else {
            visuals.widgets.noninteractive.weak_bg_fill
        };
        painter.rect_filled(card, 5, fill);
        painter.rect_filled(
            Rect::from_min_max(card.min, Pos2::new(card.min.x + 4.0, card.max.y)),
            CornerRadius {
                nw: 5,
                sw: 5,
                ne: 0,
                se: 0,
            },
            color,
        );
    }

    let text_painter = painter.with_clip_rect(card.shrink2(vec2(2.0, 0.0)));
    let title_galley =
        painter.layout_no_wrap(entry.title.clone(), FontId::proportional(15.0), text_color);
    let title_width = title_galley.size().x;
    text_painter.galley(
        Pos2::new(card.left() + 12.0, center_y - title_galley.size().y / 2.0),
        title_galley,
        text_color,
    );
    text_painter.text(
        Pos2::new(card.left() + 12.0 + title_width + 10.0, center_y),
        Align2::LEFT_CENTER,
        &entry.detail,
        FontId::proportional(13.0),
        weak_color,
    );

    if response.clicked() {
        *action = UiAction::OpenPage(entry.page_id);
    }
}

fn format_day(start: Option<NaiveDate>, day: Option<i32>) -> String {
    let Some(day) = day else {
        return "Undated".to_owned();
    };
    if day <= 0 {
        return "Pre event".to_owned();
    }
    let Some(start) = start else {
        return format!("Day {day}");
    };
    match shift_date(start, day) {
        Some(date) => format!("Day {day} · {date}"),
        None => format!("Day {day}"),
    }
}

/// Calendar date of `day`, where day 1 is the project's start date.
fn shift_date(date: NaiveDate, day: i32) -> Option<NaiveDate> {
    let days = u64::try_from(day.checked_sub(1)?).ok()?;
    date.checked_add_days(Days::new(days))
}
