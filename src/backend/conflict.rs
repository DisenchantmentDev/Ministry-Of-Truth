/// Structured fields stored on a conflict page.
///
/// A conflict tracks a long-running dispute or tension between groups and
/// individuals. It spans a range of days; a missing end means it is ongoing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConflictMeta {
    /// First day of the conflict.
    pub start: Option<i32>,
    /// Minutes into the first day's session. Only meaningful when `start` is set.
    pub start_time: Option<u32>,
    /// Last day of the conflict. `None` while it is still going.
    pub end: Option<i32>,
    /// Minutes into the last day's session. Only meaningful when `end` is set.
    pub end_time: Option<u32>,
    /// Titles of the nation / group pages involved.
    pub groups: Vec<String>,
    /// Titles of the player pages involved.
    pub individuals: Vec<String>,
}

impl ConflictMeta {
    /// Put the start and end in order if they were entered backwards.
    ///
    /// A missing time counts as the start of the day (0:00) when comparing.
    pub(crate) fn order_days(&mut self) {
        if let (Some(start), Some(end)) = (self.start, self.end) {
            let start_key = (start, self.start_time.unwrap_or(0));
            let end_key = (end, self.end_time.unwrap_or(0));
            if end_key < start_key {
                std::mem::swap(&mut self.start, &mut self.end);
                std::mem::swap(&mut self.start_time, &mut self.end_time);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ConflictMeta;

    #[test]
    fn backwards_range_is_swapped() {
        let mut meta = ConflictMeta {
            start: Some(10),
            end: Some(2),
            ..ConflictMeta::default()
        };
        meta.order_days();
        assert_eq!((meta.start, meta.end), (Some(2), Some(10)));
    }

    #[test]
    fn backwards_times_on_the_same_day_are_swapped() {
        let mut meta = ConflictMeta {
            start: Some(3),
            start_time: Some(90),
            end: Some(3),
            end_time: Some(30),
            ..ConflictMeta::default()
        };
        meta.order_days();
        assert_eq!((meta.start_time, meta.end_time), (Some(30), Some(90)));
    }

    #[test]
    fn untimed_end_on_the_same_day_is_not_swapped() {
        let mut meta = ConflictMeta {
            start: Some(3),
            end: Some(3),
            ..ConflictMeta::default()
        };
        meta.order_days();
        assert_eq!((meta.start, meta.end), (Some(3), Some(3)));
    }
}
