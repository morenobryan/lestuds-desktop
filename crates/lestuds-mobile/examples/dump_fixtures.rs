//! Writes the JSON the Swift tests decode, captured from the real core.
//!
//!     cargo run -p lestuds-mobile --example dump_fixtures -- apps/ios/LestudsMobileKit/Tests/LestudsMobileKitTests/Fixtures
//!
//! Ids and times differ on every run, so the files are committed output, not a generated
//! check. Rerun this when the contract changes, and the Swift decoding tests show what broke.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::too_many_lines,
    clippy::similar_names
)]

use std::path::PathBuf;

use lestuds_core::{ItemId, Medium};
use lestuds_desktop::{DesktopService, NewEntry};
use lestuds_mobile::MobileCore;
use lestuds_store::{Content, ExtractionWrite};
use serde_json::{json, Value};

struct Dump {
    core: MobileCore,
    out: PathBuf,
}

impl Dump {
    fn call(&self, request: &Value) -> Value {
        serde_json::from_str(&self.core.call_json(&request.to_string())).unwrap()
    }

    fn save(&self, name: &str, value: &Value) {
        let text = serde_json::to_string_pretty(value).unwrap();
        std::fs::write(self.out.join(format!("{name}.json")), text + "\n").unwrap();
        println!("wrote {name}.json");
    }

    fn id(value: &Value) -> String {
        value["id"].as_str().unwrap().to_owned()
    }

    fn add(&self, title: &str, medium: &str, lane: Option<&str>, minutes: u32) -> Value {
        self.call(&json!({
            "type": "addEntry", "title": title, "medium": medium, "lane": lane,
            "minutes": minutes, "url": if matches!(medium, "video" | "paper" | "article") {
                Some(format!("https://example.invalid/{}", title.to_lowercase().replace(' ', "-")))
            } else { None }
        }))
    }
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).expect("output directory"));
    std::fs::create_dir_all(&out).unwrap();
    let home = std::env::temp_dir().join(format!("lestuds-fixtures-{}", ItemId::new()));
    let core = MobileCore::open(home.clone(), home.join("shared"), Box::new(|| {})).unwrap();
    let dump = Dump { core, out };

    let rust = Dump::id(&dump.call(&json!({"type": "createLane", "name": "Rust"})));
    let design = Dump::id(&dump.call(&json!({"type": "createLane", "name": "Design"})));
    dump.call(&json!({"type": "setFocus", "lane": rust}));
    dump.call(&json!({"type": "setLaneColour", "id": design, "colour": 3}));

    // A stored article, so the reader has blocks.
    let article = ItemId::new();
    let url = "https://example.invalid/ownership".to_owned();
    let service = DesktopService::open(&home).unwrap();
    service
        .create_entry(
            NewEntry {
                id: article,
                link: Some(url.clone()),
                title: "Ownership, from first principles".to_owned(),
                notes: None,
                medium: Medium::Article,
                est_minutes: None,
                section: Some(rust.parse().unwrap()),
                content: Some(ExtractionWrite {
                    source_url: url,
                    content: Content {
                        html: concat!(
                            "<h2>Why it matters</h2>",
                            "<p>Borrowing is <em>the</em> idea; see <a href=\"https://example.com/book\">the book</a> and <strong>read it</strong> with <code>cargo doc</code>.</p>",
                            "<blockquote><p>Memory safety without a collector.</p></blockquote>",
                            "<ul><li>Move</li><li>Borrow</li></ul><ol><li>Compile</li><li>Run</li></ol>",
                            "<pre><code class=\"language-rust\">let s = String::new();</code></pre>",
                            "<img src=\"https://example.com/a.png\" alt=\"A diagram\"><hr><p>Done.</p>"
                        )
                        .to_owned(),
                        text: "Why it matters Borrowing is the idea; ownership everywhere.".to_owned(),
                        word_count: 900,
                    },
                    title: "Ownership, from first principles".to_owned(),
                    byline: Some("Ferris".to_owned()),
                    site: Some("example.invalid".to_owned()),
                    est_minutes: 12,
                }),
            },
            time::OffsetDateTime::now_utc(),
        )
        .unwrap();
    drop(service);

    let video = Dump::id(&dump.add("A talk on lifetimes", "video", Some(&rust), 25));
    let book = Dump::id(&dump.add("The Rust Programming Language", "book", Some(&rust), 600));
    dump.call(&json!({"type": "setPages", "id": book, "page": 120, "totalPages": 560}));
    dump.add("Type design notes", "project", Some(&design), 40);
    let done = Dump::id(&dump.add("A finished essay", "paper", Some(&design), 10));
    dump.call(&json!({"type": "complete", "id": done}));
    let inbox = dump.call(
        &json!({"type": "addEntry", "title": "Loose idea", "medium": "project", "minutes": null}),
    );
    let captured =
        dump.call(&json!({"type": "captureLink", "url": "https://example.invalid/captured"}));
    let duplicate =
        dump.call(&json!({"type": "captureLink", "url": "https://example.invalid/captured"}));

    let article = article.to_string();
    dump.save(
        "bench",
        &dump.call(&json!({"type": "bench", "minutes": 30, "place": "phone", "lane": null})),
    );
    dump.save(
        "bench_open",
        &dump.call(&json!({"type": "bench", "minutes": null, "place": "desk", "lane": rust})),
    );
    dump.save("lanes", &dump.call(&json!({"type": "lanes"})));
    dump.save(
        "lane_items",
        &dump.call(&json!({"type": "laneItems", "lane": rust})),
    );
    dump.save("inbox", &dump.call(&json!({"type": "inbox"})));
    dump.save("library", &dump.call(&json!({"type": "library"})));
    dump.save(
        "item_video",
        &dump.call(&json!({"type": "item", "id": video})),
    );
    dump.save(
        "item_book",
        &dump.call(&json!({"type": "item", "id": book})),
    );
    dump.save(
        "item_inbox",
        &dump.call(&json!({"type": "item", "id": Dump::id(&inbox)})),
    );
    dump.save(
        "item_article",
        &dump.call(&json!({"type": "item", "id": article})),
    );
    dump.save(
        "reader",
        &dump.call(&json!({"type": "reader", "id": article})),
    );
    dump.save(
        "search",
        &dump.call(&json!({"type": "search", "query": "borrowing", "limit": 10})),
    );
    dump.save("settings", &dump.call(&json!({"type": "settings"})));
    let completed = dump.call(&json!({"type": "complete", "id": video}));
    dump.save("ok_undo", &completed);
    dump.save("ok_duplicate", &duplicate);
    dump.save("ok_capture", &captured);
    dump.save(
        "error",
        &dump.call(&json!({"type": "item", "id": "not-a-uuid"})),
    );
    dump.save(
        "widget",
        &dump.call(&json!({"type": "widgetSnapshot", "minutes": 30})),
    );

    let captures = home.join("shared").join("captures");
    std::fs::create_dir_all(&captures).unwrap();
    std::fs::write(
        captures.join("a.json"),
        r#"{"url":"https://example.invalid/shared","title":"Shared page","capturedAt":"2026-12-09T08:30:00Z"}"#,
    )
    .unwrap();
    std::fs::write(captures.join("b.json"), "not json").unwrap();
    dump.save("ingested", &dump.call(&json!({"type": "ingestCaptures"})));

    dump.core_close();
    std::fs::remove_dir_all(home).ok();
}

impl Dump {
    fn core_close(self) {
        self.core.close();
    }
}
