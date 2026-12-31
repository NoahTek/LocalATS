use std::collections::BTreeMap;

use chrono::{DateTime, Duration, NaiveDateTime, SecondsFormat, Utc};
use serde_json::{Map, Number, Value};

use crate::models::{SyncChange, SyncTable};

use super::LOCAL_ONLY_BLOB_COLS;

/// Maximum allowed positive clock skew (in seconds) for `updated_at` relative
/// to the server's wall clock at push ingress.
pub(super) const MAX_FUTURE_CLOCK_SKEW_SECS: i64 = 5 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LwwDecision {
    IncomingWins,
    ExistingWins,
    Identical,
}

/// Normalize an RFC 3339 or SQLite UTC timestamp string into `DateTime<Utc>`.
pub fn parse_sync_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(naive.and_utc());
        }
    }
    None
}

/// Format a timestamp as normalized UTC RFC 3339 with microsecond precision.
pub fn normalize_sync_timestamp(raw: &str) -> String {
    match parse_sync_timestamp(raw) {
        Some(dt) => dt.to_rfc3339_opts(SecondsFormat::Micros, true),
        None => raw.trim().to_string(),
    }
}

/// Current UTC timestamp formatted for sync columns.
pub fn now_sync_timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

#[derive(Debug, Clone, Copy)]
enum CanonicalNum {
    Int(i64),
    Float(f64),
}

impl CanonicalNum {
    fn from_f64(f: f64) -> Option<Self> {
        if !f.is_finite() {
            return None;
        }
        if f == 0.0 {
            return Some(Self::Int(0));
        }
        if f.fract() == 0.0 && (-9223372036854775808.0..9223372036854775808.0).contains(&f) {
            Some(Self::Int(f as i64))
        } else {
            Some(Self::Float(f))
        }
    }

    fn from_json(n: &Number) -> Option<Self> {
        if let Some(i) = n.as_i64() {
            Some(Self::Int(i))
        } else if let Some(u) = n.as_u64() {
            Self::from_f64(u as f64)
        } else {
            n.as_f64().and_then(Self::from_f64)
        }
    }

    fn cmp_int_float(i: i64, f: f64) -> std::cmp::Ordering {
        if f >= 9223372036854775808.0 {
            return std::cmp::Ordering::Less;
        }
        if f < -9223372036854775808.0 {
            return std::cmp::Ordering::Greater;
        }
        let trunc = f.trunc() as i64;
        match i.cmp(&trunc) {
            std::cmp::Ordering::Equal => {
                let frac = f.fract();
                if frac > 0.0 {
                    std::cmp::Ordering::Less
                } else if frac < 0.0 {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            }
            ord => ord,
        }
    }
}

impl PartialEq for CanonicalNum {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for CanonicalNum {}

impl PartialOrd for CanonicalNum {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CanonicalNum {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (*self, *other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (Self::Float(a), Self::Float(b)) => a.total_cmp(&b),
            (Self::Int(i), Self::Float(f)) => Self::cmp_int_float(i, f),
            (Self::Float(f), Self::Int(i)) => Self::cmp_int_float(i, f).reverse(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum CanonicalVal {
    Null,
    Num(CanonicalNum),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct CanonicalPayload(Vec<CanonicalVal>);

fn canonicalize_json_value(val: &Value) -> Value {
    match val {
        Value::Null => Value::Null,
        Value::Bool(b) => Value::Number(Number::from(if *b { 1 } else { 0 })),
        Value::Number(n) => match CanonicalNum::from_json(n) {
            Some(CanonicalNum::Int(i)) => Value::Number(Number::from(i)),
            Some(CanonicalNum::Float(f)) => Number::from_f64(f)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            None => Value::Null,
        },
        Value::String(s) => Value::String(s.clone()),
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json_value).collect()),
        Value::Object(map) => {
            let mut sorted: BTreeMap<&str, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.as_str(), canonicalize_json_value(v));
            }
            let out: Map<String, Value> = sorted
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
            Value::Object(out)
        }
    }
}

fn canonical_json_string(val: &Value) -> String {
    let normalized = canonicalize_json_value(val);
    serde_json::to_string(&normalized).unwrap_or_default()
}

fn canonical_val_from_json(val: &Value) -> CanonicalVal {
    match val {
        Value::Null => CanonicalVal::Null,
        Value::Bool(b) => CanonicalVal::Num(CanonicalNum::Int(if *b { 1 } else { 0 })),
        Value::Number(n) => CanonicalNum::from_json(n)
            .map(CanonicalVal::Num)
            .unwrap_or(CanonicalVal::Null),
        Value::String(s) => CanonicalVal::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => CanonicalVal::Text(canonical_json_string(val)),
    }
}

/// Normalize a payload into a deterministic typed ordering key for tie-breaking
/// and equality checks (excluding sync metadata and local blob flags).
pub(super) fn canonical_payload_key(
    table: SyncTable,
    payload: &Map<String, Value>,
) -> CanonicalPayload {
    let mut vals = Vec::with_capacity(table.columns().len());
    for col in table.columns() {
        if matches!(*col, "sync_seq" | "updated_at" | "deleted_at") {
            continue;
        }
        if table.is_file_backed() && LOCAL_ONLY_BLOB_COLS.contains(col) {
            continue;
        }
        let Some(val) = payload.get(*col) else {
            vals.push(CanonicalVal::Null);
            continue;
        };
        let cv = match (table, *col, val) {
            (SyncTable::CandidateProfiles, "email", Value::String(s)) => {
                let trimmed = s.trim().to_lowercase();
                if trimmed.is_empty() {
                    CanonicalVal::Null
                } else {
                    CanonicalVal::Text(trimmed)
                }
            }
            (SyncTable::SkillAliases, "surface_form", Value::String(s)) => {
                CanonicalVal::Text(s.trim().to_lowercase())
            }
            (SyncTable::CalendarEvents, "starts_at" | "ends_at", Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    CanonicalVal::Null
                } else {
                    CanonicalVal::Text(normalize_sync_timestamp(trimmed))
                }
            }
            (_, _, other) => canonical_val_from_json(other),
        };
        vals.push(cv);
    }
    CanonicalPayload(vals)
}

pub(super) fn is_beyond_future_clock_skew(dt: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let max_valid_ts = now
        .checked_add_signed(Duration::seconds(MAX_FUTURE_CLOCK_SKEW_SECS))
        .unwrap_or(DateTime::<Utc>::MAX_UTC);
    dt > max_valid_ts
}

/// Deterministic, wall-clock-independent LWW comparison between an incoming
/// change and the existing row.
///
/// Order of precedence:
/// 1. Parseable UTC timestamps beat malformed/empty timestamps.
/// 2. When both parse, newer UTC instant wins.
/// 3. When neither parses, compare trimmed raw strings lexicographically.
/// 4. On equal timestamp, soft-delete tombstone (`deleted_at IS NOT NULL`) wins over live row.
/// 5. On equal timestamp and tombstone state, compare typed `CanonicalPayload`.
/// 6. If timestamp, tombstone state, and canonical payload are identical, returns `Identical`.
pub(super) fn compare_lww(incoming: &SyncChange, existing: &SyncChange) -> LwwDecision {
    let ts_cmp = match (
        parse_sync_timestamp(&incoming.updated_at),
        parse_sync_timestamp(&existing.updated_at),
    ) {
        (Some(inc_dt), Some(ex_dt)) => inc_dt.cmp(&ex_dt),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => incoming.updated_at.trim().cmp(existing.updated_at.trim()),
    };

    if ts_cmp.is_gt() {
        return LwwDecision::IncomingWins;
    }
    if ts_cmp.is_lt() {
        return LwwDecision::ExistingWins;
    }

    let inc_deleted = incoming.deleted_at.is_some();
    let ex_deleted = existing.deleted_at.is_some();
    if inc_deleted != ex_deleted {
        return if inc_deleted {
            LwwDecision::IncomingWins
        } else {
            LwwDecision::ExistingWins
        };
    }

    let inc_key = canonical_payload_key(incoming.table, &incoming.payload);
    let ex_key = canonical_payload_key(existing.table, &existing.payload);
    match inc_key.cmp(&ex_key) {
        std::cmp::Ordering::Greater => LwwDecision::IncomingWins,
        std::cmp::Ordering::Less => LwwDecision::ExistingWins,
        std::cmp::Ordering::Equal => LwwDecision::Identical,
    }
}

pub(super) fn lww_existing_won_reason(
    incoming: &SyncChange,
    existing: &SyncChange,
) -> &'static str {
    match (
        parse_sync_timestamp(&incoming.updated_at),
        parse_sync_timestamp(&existing.updated_at),
    ) {
        (Some(inc_dt), Some(ex_dt)) if inc_dt == ex_dt => "lww_tie_break_existing_won",
        (None, Some(_)) => "lww_invalid_timestamp",
        (None, None) if incoming.updated_at.trim() == existing.updated_at.trim() => {
            "lww_tie_break_existing_won"
        }
        _ => "lww_stale_timestamp",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_num_total_order_across_i64_bounds() {
        let mut vals = vec![
            CanonicalNum::from_f64(1e20).unwrap(),
            CanonicalNum::from_f64(9223372036854775808.0).unwrap(), // 2^63
            CanonicalNum::Int(i64::MAX),
            CanonicalNum::from_f64(1.5).unwrap(),
            CanonicalNum::Int(1),
            CanonicalNum::Int(0),
            CanonicalNum::Int(-1),
            CanonicalNum::from_f64(-1.5).unwrap(),
            CanonicalNum::Int(i64::MIN),
            CanonicalNum::from_f64(-9223372036854775808.0).unwrap(), // -2^63 == i64::MIN
            CanonicalNum::from_f64(-1e20).unwrap(),
        ];
        vals.sort();

        assert_eq!(vals[0], CanonicalNum::Float(-1e20));
        assert_eq!(vals[1], CanonicalNum::Int(i64::MIN));
        assert_eq!(vals[2], CanonicalNum::Int(i64::MIN));
        assert_eq!(vals[3], CanonicalNum::Float(-1.5));
        assert_eq!(vals[4], CanonicalNum::Int(-1));
        assert_eq!(vals[5], CanonicalNum::Int(0));
        assert_eq!(vals[6], CanonicalNum::Int(1));
        assert_eq!(vals[7], CanonicalNum::Float(1.5));
        assert_eq!(vals[8], CanonicalNum::Int(i64::MAX));
        assert_eq!(vals[9], CanonicalNum::Float(9223372036854775808.0));
        assert_eq!(vals[10], CanonicalNum::Float(1e20));

        // Verify strict ordering and antisymmetry for extreme pairs
        assert!(CanonicalNum::Int(i64::MAX) < CanonicalNum::Float(9223372036854775808.0));
        assert!(CanonicalNum::Float(9223372036854775808.0) > CanonicalNum::Int(i64::MAX));
        assert!(CanonicalNum::Int(i64::MAX) < CanonicalNum::Float(1e20));
        assert!(CanonicalNum::Float(1e20) > CanonicalNum::Int(i64::MAX));
        assert!(CanonicalNum::Int(i64::MIN) > CanonicalNum::Float(-1e20));
        assert!(CanonicalNum::Float(-1e20) < CanonicalNum::Int(i64::MIN));
        assert_eq!(
            CanonicalNum::Int(i64::MIN),
            CanonicalNum::from_f64(-9223372036854775808.0).unwrap()
        );
        assert!(CanonicalNum::Int(i64::MAX) > CanonicalNum::Float(9223372036854774784.0));
    }
}
