/// Structured fields stored on a location page.
///
/// A location marks a land mass, geographic feature, or any place that nations
/// and groups can be found in. Its header only ties those groups together.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocationMeta {
    /// Titles of the nation / group pages found at this location.
    pub groups: Vec<String>,
}
