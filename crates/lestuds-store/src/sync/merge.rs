//! The merge rules of the sync design, as pure functions.
//!
//! Every function here decides from its arguments alone, with no database or clock, so each
//! rule is unit-tested and both devices reach the same answer from the same inputs.

use std::cmp::Ordering;

use serde_json::Value;
use time::OffsetDateTime;

use super::record::ItemPayload;

/// Who won a merge decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Winner {
    /// The copy already on this device.
    Local,
    /// The copy that arrived.
    Remote,
}

/// A record waiting in this device's outbox.
#[derive(Debug, Clone, Copy)]
pub struct Local<'a> {
    /// When it was changed here, in unix milliseconds.
    pub modified_at: i64,
    /// A pending deletion.
    pub deleted: bool,
    /// The payload as it would be sent; `None` for a deletion.
    pub payload: Option<&'a Value>,
}

/// A record that arrived from the other device.
#[derive(Debug, Clone, Copy)]
pub struct Remote<'a> {
    /// When it was changed there, in unix milliseconds; `0` for "unknown".
    pub modified_at: i64,
    /// A deletion.
    pub deleted: bool,
    /// The payload; `None` for a deletion.
    pub payload: Option<&'a Value>,
}

/// JSON with every object's keys in sorted order and no whitespace, so two devices that hold
/// the same value produce the same bytes whatever order their serializers used.
#[must_use]
pub fn canonical_json(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push(b'{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(Value::String(key.clone()).to_string().as_bytes());
                out.push(b':');
                if let Some(inner) = map.get(key) {
                    write_canonical(inner, out);
                }
            }
            out.push(b'}');
        }
        Value::Array(items) => {
            out.push(b'[');
            for (i, inner) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_canonical(inner, out);
            }
            out.push(b']');
        }
        scalar => out.extend_from_slice(scalar.to_string().as_bytes()),
    }
}

/// Rules 1 and 2: last writer wins per record, and deletes win ties.
///
/// - No pending local change: the remote copy applies.
/// - Remote deletion against a local edit: the deletion wins when its time is unknown (`0`,
///   what `CloudKit` reports) or is at or after the edit; a later local edit wins.
/// - Remote edit against a local deletion: the deletion wins at the same or a later time,
///   so a stale edit cannot bring a deleted record back.
/// - Two edits: the later `modified_at` wins. On an exact tie the payload with the larger
///   [`canonical_json`] wins, so both devices pick the same one. Identical payloads resolve
///   to `Remote`, which drops the redundant pending change.
/// - Two deletions: `Remote`, which drops the redundant pending tombstone.
#[must_use]
pub fn resolve(local: Option<&Local<'_>>, remote: &Remote<'_>) -> Winner {
    let Some(local) = local else {
        return Winner::Remote;
    };
    match (local.deleted, remote.deleted) {
        (true, true) => Winner::Remote,
        (false, true) => {
            if remote.modified_at == 0 || remote.modified_at >= local.modified_at {
                Winner::Remote
            } else {
                Winner::Local
            }
        }
        (true, false) => {
            if local.modified_at >= remote.modified_at {
                Winner::Local
            } else {
                Winner::Remote
            }
        }
        (false, false) => match local.modified_at.cmp(&remote.modified_at) {
            Ordering::Greater => Winner::Local,
            Ordering::Less => Winner::Remote,
            Ordering::Equal => break_tie(local.payload, remote.payload),
        },
    }
}

fn break_tie(local: Option<&Value>, remote: Option<&Value>) -> Winner {
    let bytes = |value: Option<&Value>| value.map_or_else(Vec::new, canonical_json);
    if bytes(local) > bytes(remote) {
        Winner::Local
    } else {
        Winner::Remote
    }
}

/// Rule 3: two items share a URL. The one with the smaller `(added_at, id)` wins.
///
/// `existing` is the item already here, `incoming` the one that arrived.
#[must_use]
pub fn duplicate_url_winner(
    existing: (OffsetDateTime, &str),
    incoming: (OffsetDateTime, &str),
) -> Winner {
    if incoming < existing {
        Winner::Remote
    } else {
        Winner::Local
    }
}

/// Rule 4: two lanes share a name. The lane with the smaller id wins.
#[must_use]
pub fn duplicate_lane_winner(existing_id: &str, incoming_id: &str) -> Winner {
    if incoming_id < existing_id {
        Winner::Remote
    } else {
        Winner::Local
    }
}

/// Rule 5: the lanes whose focus flag must be cleared when `incoming` is applied.
///
/// `lanes` are `(id, is_focus)` pairs of the other lanes on this device.
#[must_use]
pub fn lanes_to_unfocus<'a>(
    lanes: &[(&'a str, bool)],
    incoming_id: &str,
    incoming_is_focus: bool,
) -> Vec<&'a str> {
    if !incoming_is_focus {
        return Vec::new();
    }
    lanes
        .iter()
        .filter(|(id, focus)| *focus && *id != incoming_id)
        .map(|(id, _)| *id)
        .collect()
}

/// Why an incoming item was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidItem {
    /// `inbox` exactly when there is no lane.
    LaneStateMismatch,
    /// The priority is not a finite number.
    PriorityNotFinite,
    /// An estimate of zero minutes.
    ZeroEstimate,
}

impl InvalidItem {
    /// A short reason for logs and tests.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::LaneStateMismatch => "an item is in the inbox exactly when it has no lane",
            Self::PriorityNotFinite => "priority must be finite",
            Self::ZeroEstimate => "an estimate must be positive",
        }
    }
}

/// Rule 6: an incoming item must satisfy the state rules of `lestuds-core` and the table's
/// checks before it is applied.
///
/// # Errors
///
/// Returns the first violated invariant.
pub fn check_item(item: &ItemPayload) -> Result<(), InvalidItem> {
    use lestuds_core::ItemState;
    if (item.state == ItemState::Inbox) != item.section_id.is_none() {
        return Err(InvalidItem::LaneStateMismatch);
    }
    if !item.priority.is_finite() {
        return Err(InvalidItem::PriorityNotFinite);
    }
    if item.est_minutes == Some(0) {
        return Err(InvalidItem::ZeroEstimate);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use lestuds_core::{ExtractionStatus, ItemState, Medium};
    use serde_json::json;

    use super::*;

    fn at(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_767_225_600 + secs).unwrap()
    }

    fn local(modified_at: i64, deleted: bool, payload: Option<&Value>) -> Local<'_> {
        Local {
            modified_at,
            deleted,
            payload,
        }
    }

    fn remote(modified_at: i64, deleted: bool, payload: Option<&Value>) -> Remote<'_> {
        Remote {
            modified_at,
            deleted,
            payload,
        }
    }

    #[test]
    fn canonical_json_ignores_key_order_and_whitespace() {
        let a = json!({"b": [1, {"y": 1, "x": 2}], "a": "s"});
        let b: Value = serde_json::from_str(r#"{ "a":"s", "b":[1,{"x":2,"y":1}] }"#).unwrap();
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(
            String::from_utf8(canonical_json(&a)).unwrap(),
            r#"{"a":"s","b":[1,{"x":2,"y":1}]}"#
        );
    }

    #[test]
    fn a_remote_record_with_no_pending_change_applies() {
        let p = json!({"t": 1});
        assert_eq!(resolve(None, &remote(5, false, Some(&p))), Winner::Remote);
        assert_eq!(resolve(None, &remote(0, true, None)), Winner::Remote);
    }

    #[test]
    fn the_later_edit_wins_in_both_directions() {
        let (a, b) = (json!({"t": "a"}), json!({"t": "b"}));
        assert_eq!(
            resolve(
                Some(&local(10, false, Some(&a))),
                &remote(20, false, Some(&b))
            ),
            Winner::Remote
        );
        assert_eq!(
            resolve(
                Some(&local(30, false, Some(&a))),
                &remote(20, false, Some(&b))
            ),
            Winner::Local
        );
    }

    #[test]
    fn an_exact_tie_goes_to_the_larger_payload_on_both_devices() {
        let (small, large) = (json!({"t": "a"}), json!({"t": "b"}));
        // Device one holds `small` and receives `large`; device two the reverse.
        let on_one = resolve(
            Some(&local(7, false, Some(&small))),
            &remote(7, false, Some(&large)),
        );
        let on_two = resolve(
            Some(&local(7, false, Some(&large))),
            &remote(7, false, Some(&small)),
        );
        assert_eq!(
            on_one,
            Winner::Remote,
            "device one adopts the larger payload"
        );
        assert_eq!(on_two, Winner::Local, "device two keeps it");
    }

    #[test]
    fn identical_payloads_on_a_tie_resolve_to_remote() {
        let p = json!({"t": "a", "u": 1});
        let q: Value = serde_json::from_str(r#"{"u":1,"t":"a"}"#).unwrap();
        assert_eq!(
            resolve(
                Some(&local(7, false, Some(&p))),
                &remote(7, false, Some(&q))
            ),
            Winner::Remote
        );
    }

    #[test]
    fn the_winner_is_the_same_whichever_device_asks() {
        let payloads = [
            json!({"t": "a"}),
            json!({"t": "b"}),
            json!({"t": "c", "u": 1}),
        ];
        let times = [1_i64, 5, 5, 9];
        for (pa, ta) in payloads
            .iter()
            .flat_map(|p| times.iter().map(move |t| (p, *t)))
        {
            for (pb, tb) in payloads
                .iter()
                .flat_map(|p| times.iter().map(move |t| (p, *t)))
            {
                let one = resolve(
                    Some(&local(ta, false, Some(pa))),
                    &remote(tb, false, Some(pb)),
                );
                let two = resolve(
                    Some(&local(tb, false, Some(pb))),
                    &remote(ta, false, Some(pa)),
                );
                let chosen_on_one = if one == Winner::Local { pa } else { pb };
                let chosen_on_two = if two == Winner::Local { pb } else { pa };
                assert_eq!(
                    canonical_json(chosen_on_one),
                    canonical_json(chosen_on_two),
                    "({ta},{pa}) vs ({tb},{pb})"
                );
            }
        }
    }

    #[test]
    fn a_remote_delete_beats_an_edit_at_the_same_or_earlier_time() {
        let p = json!({"t": 1});
        assert_eq!(
            resolve(Some(&local(10, false, Some(&p))), &remote(10, true, None)),
            Winner::Remote
        );
        assert_eq!(
            resolve(Some(&local(10, false, Some(&p))), &remote(11, true, None)),
            Winner::Remote
        );
        assert_eq!(
            resolve(Some(&local(10, false, Some(&p))), &remote(9, true, None)),
            Winner::Local
        );
    }

    #[test]
    fn a_remote_delete_of_unknown_time_beats_any_edit() {
        let p = json!({"t": 1});
        assert_eq!(
            resolve(
                Some(&local(i64::MAX, false, Some(&p))),
                &remote(0, true, None)
            ),
            Winner::Remote
        );
    }

    #[test]
    fn a_local_delete_beats_a_remote_edit_at_the_same_or_earlier_time() {
        let p = json!({"t": 1});
        assert_eq!(
            resolve(Some(&local(10, true, None)), &remote(10, false, Some(&p))),
            Winner::Local
        );
        assert_eq!(
            resolve(Some(&local(10, true, None)), &remote(9, false, Some(&p))),
            Winner::Local
        );
        assert_eq!(
            resolve(Some(&local(10, true, None)), &remote(11, false, Some(&p))),
            Winner::Remote
        );
    }

    #[test]
    fn two_deletes_drop_the_redundant_tombstone() {
        assert_eq!(
            resolve(Some(&local(10, true, None)), &remote(0, true, None)),
            Winner::Remote
        );
    }

    #[test]
    fn the_older_item_wins_a_duplicate_url() {
        let early = at(0);
        let late = at(86_400);
        assert_eq!(
            duplicate_url_winner((late, "a"), (early, "z")),
            Winner::Remote
        );
        assert_eq!(
            duplicate_url_winner((early, "z"), (late, "a")),
            Winner::Local
        );
    }

    #[test]
    fn a_duplicate_url_added_at_the_same_instant_goes_to_the_smaller_id() {
        let t = at(0);
        assert_eq!(duplicate_url_winner((t, "b"), (t, "a")), Winner::Remote);
        assert_eq!(duplicate_url_winner((t, "a"), (t, "b")), Winner::Local);
    }

    #[test]
    fn the_smaller_lane_id_wins_a_duplicate_name() {
        assert_eq!(duplicate_lane_winner("b", "a"), Winner::Remote);
        assert_eq!(duplicate_lane_winner("a", "b"), Winner::Local);
    }

    #[test]
    fn a_focus_lane_clears_every_other_focus_flag() {
        let lanes = [("a", true), ("b", false), ("c", true), ("d", true)];
        assert_eq!(lanes_to_unfocus(&lanes, "d", true), ["a", "c"]);
        assert_eq!(lanes_to_unfocus(&lanes, "d", false), Vec::<&str>::new());
    }

    fn item(state: ItemState, section: Option<&str>) -> ItemPayload {
        ItemPayload {
            url: None,
            title: "t".into(),
            byline: None,
            site: None,
            medium: Medium::Project,
            section_id: section.map(str::to_string),
            est_minutes: Some(5),
            total_minutes: None,
            state,
            priority: 1.0,
            total_pages: None,
            snoozed_until: None,
            extraction_status: ExtractionStatus::Manual,
            word_count: None,
            notes: None,
            added_at: "2026-01-01T00:00:00.000000000Z".into(),
            started_at: None,
            finished_at: None,
        }
    }

    #[test]
    fn an_item_is_in_the_inbox_exactly_when_it_has_no_lane() {
        assert_eq!(check_item(&item(ItemState::Inbox, None)), Ok(()));
        for state in [
            ItemState::Queued,
            ItemState::Reading,
            ItemState::Done,
            ItemState::Archived,
        ] {
            assert_eq!(check_item(&item(state, Some("lane"))), Ok(()));
            assert_eq!(
                check_item(&item(state, None)),
                Err(InvalidItem::LaneStateMismatch)
            );
        }
        assert_eq!(
            check_item(&item(ItemState::Inbox, Some("lane"))),
            Err(InvalidItem::LaneStateMismatch)
        );
    }

    #[test]
    fn other_table_checks_are_enforced_before_applying() {
        let mut bad = item(ItemState::Inbox, None);
        bad.priority = f64::NAN;
        assert_eq!(check_item(&bad), Err(InvalidItem::PriorityNotFinite));
        let mut zero = item(ItemState::Inbox, None);
        zero.est_minutes = Some(0);
        assert_eq!(check_item(&zero), Err(InvalidItem::ZeroEstimate));
    }
}
