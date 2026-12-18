//! Two (and three) stores, random edit sequences, a fake relay: after the devices settle,
//! their libraries are identical and nothing is left to send.

use lestuds_core::{ItemId, SectionId, UuidGen};
use lestuds_store::{Content, MetadataPatch, MoveDirection};
use time::{Duration, OffsetDateTime};

use crate::support::{dump, inbox_item, pending_ids, Device, Relay, Stats};

/// A small seeded generator; the tests need repeatability, not quality.
struct Lcg(u64);

impl Lcg {
    const fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap()).unwrap()
    }

    fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        items[self.below(items.len())]
    }

    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

const LANES: [&str; 3] = ["Rust", "Swift", "Papers"];
const URLS: [&str; 5] = [
    "https://example.com/a",
    "https://example.com/b",
    "https://example.com/c",
    "https://example.com/d",
    "https://example.com/e",
];
const WORDS: [&str; 6] = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot"];

fn item_ids(device: &Device) -> Vec<(ItemId, String)> {
    device
        .store
        .with_reader(|conn| {
            conn.prepare("SELECT id, state FROM items ORDER BY id")?
                .query_map([], |r| {
                    let id: String = r.get(0)?;
                    Ok((id.parse::<ItemId>().unwrap(), r.get::<_, String>(1)?))
                })?
                .collect()
        })
        .unwrap()
}

fn lane_ids(device: &Device) -> Vec<SectionId> {
    device
        .store
        .list_sections()
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect()
}

/// One random edit through the store's ordinary public API. Rejected edits (an illegal state
/// transition, a taken name) are simply ignored, as a user's would be.
#[allow(clippy::too_many_lines)]
fn random_edit(device: &Device, rng: &mut Lcg, tick: i64) {
    let store = &device.store;
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000 + tick).unwrap();
    let items = item_ids(device);
    let item = (!items.is_empty()).then(|| items[rng.below(items.len())].clone());
    let lanes = lane_ids(device);
    match rng.below(24) {
        0..=2 => {
            let url = if rng.chance(4) {
                None
            } else {
                Some(rng.pick(&URLS))
            };
            inbox_item(
                store,
                url,
                &format!("{} {}", rng.pick(&WORDS), rng.pick(&WORDS)),
            );
        }
        3..=5 => {
            if let Some((id, _)) = &item {
                let _ =
                    store.triage_item(&id.to_string(), rng.pick(&LANES), Some(5), &UuidGen, now);
            }
        }
        6 => {
            let _ = store.create_section(rng.pick(&LANES), &UuidGen);
        }
        7 => {
            if !lanes.is_empty() {
                let _ = store.rename_section(lanes[rng.below(lanes.len())], rng.pick(&LANES));
            }
        }
        8 => {
            if !lanes.is_empty() {
                let colour = u8::try_from(rng.below(9)).unwrap();
                let _ = store.set_section_colour(
                    lanes[rng.below(lanes.len())],
                    (colour < 8).then_some(colour),
                );
            }
        }
        9 => {
            if !lanes.is_empty() {
                let direction = if rng.chance(2) {
                    MoveDirection::Up
                } else {
                    MoveDirection::Down
                };
                let _ = store.move_section(lanes[rng.below(lanes.len())], direction);
            }
        }
        10 => {
            let target =
                (!lanes.is_empty() && !rng.chance(4)).then(|| lanes[rng.below(lanes.len())]);
            let _ = store.set_focus(target);
        }
        11 => {
            if rng.chance(4) && !lanes.is_empty() {
                let _ = store.archive_section(lanes[rng.below(lanes.len())], now);
            }
        }
        12 => {
            if let Some((id, _)) = &item {
                let _ = store.open_item(*id, now);
            }
        }
        13 => {
            if let Some((id, _)) = &item {
                let _ = store.complete_item(*id, now);
            }
        }
        14 => {
            if let Some((id, _)) = &item {
                let _ = store.set_progress(
                    *id,
                    f64::from(u32::try_from(rng.below(101)).unwrap()) / 100.0,
                    now,
                );
            }
        }
        15 => {
            if let Some((id, _)) = &item {
                let _ = store.set_position_hint(*id, Some(rng.pick(&WORDS)), now);
            }
        }
        16 => {
            if let Some((id, _)) = &item {
                let patch = MetadataPatch {
                    title: Some(format!("{} {}", rng.pick(&WORDS), rng.pick(&WORDS))),
                    notes: rng.chance(2).then(|| Some(rng.pick(&WORDS).to_string())),
                    est_minutes: rng
                        .chance(2)
                        .then(|| Some(u32::try_from(rng.below(30) + 1).unwrap())),
                    ..MetadataPatch::default()
                };
                let _ = store.update_metadata(*id, &patch, now);
            }
        }
        17 => {
            if let Some((id, _)) = &item {
                let _ = store.snooze_item(*id, now + Duration::days(3), now);
            }
        }
        18 => {
            if let Some((id, _)) = &item {
                let text = format!(
                    "{} {} {}",
                    rng.pick(&WORDS),
                    rng.pick(&WORDS),
                    rng.pick(&WORDS)
                );
                let _ = store.put_content(
                    *id,
                    &Content {
                        html: format!("<p>{text}</p>"),
                        text,
                        word_count: 3,
                    },
                );
            }
        }
        19 => {
            if let Some((id, _)) = &item {
                let direction = if rng.chance(2) {
                    MoveDirection::Up
                } else {
                    MoveDirection::Down
                };
                let _ = store.move_item(*id, direction);
            }
        }
        20 => {
            if let Some((id, _)) = &item {
                if rng.chance(2) {
                    let _ = store.bring_back_to_inbox(*id, now);
                }
            }
        }
        22 => {
            // Delete an item and capture its link again, so the old item's deletion and the
            // new item travel together.
            if let Some((id, _)) = &item {
                if let Some(url) = store.get_item(*id).unwrap().and_then(|i| i.url) {
                    let _ = store.delete_item(*id);
                    inbox_item(store, Some(&url), "recaptured");
                }
            }
        }
        23 => {
            // Archive a lane and make a new one with the same name.
            if !lanes.is_empty() {
                let lane = lanes[rng.below(lanes.len())];
                let name = store.get_section(lane).unwrap().map(|s| s.name);
                if let (Some(name), Ok(_)) = (name, store.archive_section(lane, now)) {
                    let _ = store.create_section(&name, &UuidGen);
                }
            }
        }
        _ => {
            if let Some((id, _)) = &item {
                if rng.chance(2) {
                    let _ = store.delete_item(*id);
                }
            }
        }
    }
}

fn run(seed: u64, devices: usize, edits: usize) -> Stats {
    let mut rng = Lcg(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03);
    let mut relay = Relay::chunked(1 + rng.below(4));
    let mut fleet: Vec<Device> = (0..devices).map(Device::new).collect();
    for tick in 0..edits {
        let which = rng.below(devices);
        random_edit(&fleet[which], &mut rng, i64::try_from(tick).unwrap());
        if rng.chance(3) {
            let _ = relay.sync(&mut fleet[which]);
        }
    }
    let mut handles: Vec<&mut Device> = fleet.iter_mut().collect();
    relay.settle(&mut handles);

    let first = dump(&fleet[0].store);
    for other in &fleet[1..] {
        let theirs = dump(&other.store);
        assert!(
            first == theirs,
            "seed {seed}: device {} differs from device 0\n--- only on 0 ---\n{}\n--- only on {} ---\n{}",
            other.id,
            first.iter().filter(|l| !theirs.contains(l)).cloned().collect::<Vec<_>>().join("\n"),
            other.id,
            theirs.iter().filter(|l| !first.contains(l)).cloned().collect::<Vec<_>>().join("\n"),
        );
    }
    for device in &fleet {
        assert_eq!(
            pending_ids(&device.store).len(),
            0,
            "seed {seed}: device {} still has pending changes",
            device.id
        );
        // Nothing that could still resolve is stuck. What may wait is progress or content for
        // an item this device has deleted (a revival would bring it back; otherwise it expires).
        let stuck: i64 = device
            .store
            .with_reader(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM sync_deferred d WHERE d.kind = 'item' \
                        OR EXISTS (SELECT 1 FROM items WHERE id = d.id)",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(
            stuck, 0,
            "seed {seed}: device {} has records stuck in the deferred table",
            device.id
        );
    }
    relay.stats
}

const fn total(stats: &mut Stats, more: Stats) {
    stats.local_won += more.local_won;
    stats.deferred += more.deferred;
    stats.duplicate_urls += more.duplicate_urls;
    stats.lane_merges += more.lane_merges;
    stats.dropped_other += more.dropped_other;
}

/// How many seeds a test runs: its default, or `LESTUDS_SYNC_SEEDS` for a longer soak.
fn seeds(default: u64) -> u64 {
    std::env::var("LESTUDS_SYNC_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
fn two_stores_converge_over_random_edit_sequences() {
    let mut seen = Stats::default();
    for seed in 0..seeds(60) {
        total(&mut seen, run(seed, 2, 40));
    }
    // The sequences are not vacuous: the merge rules were actually exercised.
    assert!(seen.local_won > 0, "{seen:?}");
    assert!(seen.duplicate_urls > 0, "{seen:?}");
    assert!(seen.lane_merges > 0, "{seen:?}");
    assert!(seen.deferred > 0, "{seen:?}");
}

#[test]
fn two_stores_converge_over_long_edit_sequences() {
    for seed in 1_000..1_000 + seeds(8) {
        let _ = run(seed, 2, 200);
    }
}

#[test]
fn three_stores_converge_through_one_relay() {
    for seed in 2_000..2_000 + seeds(20) {
        let _ = run(seed, 3, 60);
    }
}
