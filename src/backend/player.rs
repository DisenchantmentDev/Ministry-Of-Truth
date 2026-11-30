/// Structured fields stored on a player page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerMeta {
    pub nation: Option<String>,
    pub discord: Option<String>,
    pub death: Option<i32>,
    /// Minutes into the death day's session. Only meaningful when `death` is set.
    pub death_time: Option<u32>,
}
