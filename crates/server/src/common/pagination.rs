use serde::Deserialize;

pub(crate) const DEFAULT_LIST_LIMIT: usize = 500;
pub(crate) const MAX_LIST_LIMIT: usize = 1000;

/// Resolve optional `limit` and `offset` query parameters against default/max caps.
///
/// `limit` is clamped into `1..=max_limit` (defaulting to `default_limit` when omitted).
/// `offset` defaults to `0`.
pub(crate) fn resolve_pagination(
    limit: Option<usize>,
    offset: Option<usize>,
    default_limit: usize,
    max_limit: usize,
) -> (usize, usize) {
    let clamped_limit = limit.unwrap_or(default_limit).clamp(1, max_limit);
    let resolved_offset = offset.unwrap_or(0);
    (clamped_limit, resolved_offset)
}

/// Apply `(offset, limit)` slicing to an already-fetched `Vec<T>`.
///
/// Returns an empty `Vec` when `offset >= items.len()`.
pub(crate) fn paginate_vec<T>(items: Vec<T>, offset: usize, limit: usize) -> Vec<T> {
    items.into_iter().skip(offset).take(limit).collect()
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
pub(crate) struct UpdateNoteBody {
    pub content: String,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub job_application_id: Option<Option<String>>,
    pub pinned: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct ClientJobNoteBody {
    pub content: String,
    pub pinned: Option<bool>,
}
