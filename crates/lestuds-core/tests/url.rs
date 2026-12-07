//! Integration tests for URL canonicalization and title similarity.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::url::{canonicalize, title_key, titles_similar};
use proptest::prop_assert_eq;
use proptest::proptest;

#[test]
fn multiple_trailing_slashes_do_not_change_canonical_identity() {
    let canonical = canonicalize("https://example.com/post///").unwrap();
    assert_eq!(canonical.url, "https://example.com/post");
    assert_eq!(canonicalize(&canonical.url).unwrap(), canonical);
    let root = canonicalize("https://example.com///").unwrap();
    assert_eq!(root.url, "https://example.com/");
}

#[test]
fn tracking_params_are_stripped() {
    let a = canonicalize("https://Example.com/Post/?utm_source=x&utm_medium=y#top").expect("url");
    let b = canonicalize("https://example.com/Post").expect("url");
    assert_eq!(a.key, b.key);
    assert_eq!(a.url, "https://example.com/Post");
    assert_eq!(a.host, "example.com");
}

#[test]
fn meaningful_query_params_are_kept_and_sorted() {
    let c = canonicalize("https://x.dev/a?b=2&a=1").expect("url");
    assert_eq!(c.url, "https://x.dev/a?a=1&b=2");
}

#[test]
fn fragments_and_default_ports_are_dropped() {
    assert_eq!(
        canonicalize("http://x.dev:80/a#frag").expect("url").url,
        "http://x.dev/a"
    );
}

#[test]
fn https_default_port_is_dropped() {
    assert_eq!(
        canonicalize("https://x.dev:443/a").expect("url").url,
        "https://x.dev/a"
    );
}

#[test]
fn non_default_port_is_preserved() {
    assert_eq!(
        canonicalize("http://x.dev:8080/a").expect("url").url,
        "http://x.dev:8080/a"
    );
}

#[test]
fn trailing_slash_on_non_root_path_is_dropped() {
    assert_eq!(
        canonicalize("https://x.dev/a/").expect("url").url,
        "https://x.dev/a"
    );
}

#[test]
fn root_path_slash_is_kept() {
    assert_eq!(
        canonicalize("https://x.dev/").expect("url").url,
        "https://x.dev/"
    );
}

#[test]
fn credentials_are_dropped() {
    assert_eq!(
        canonicalize("https://user:pass@x.dev/a").expect("url").url,
        "https://x.dev/a"
    );
}

#[test]
fn scheme_and_host_are_lowercased() {
    let r = canonicalize("HTTPS://EXAMPLE.COM/A").expect("url");
    assert_eq!(r.url, "https://example.com/A");
    assert_eq!(r.host, "example.com");
}

#[test]
fn path_case_is_preserved() {
    assert_eq!(
        canonicalize("https://x.dev/AbC/DeF").expect("url").url,
        "https://x.dev/AbC/DeF"
    );
}

#[test]
fn non_http_schemes_are_rejected() {
    assert!(canonicalize("javascript:alert(1)").is_err());
    assert!(canonicalize("file:///etc/passwd").is_err());
    assert!(canonicalize("ftp://x.dev/a").is_err());
}

#[test]
fn relative_or_invalid_inputs_are_rejected() {
    assert!(canonicalize("not a url").is_err());
    assert!(canonicalize("/just/a/path").is_err());
    assert!(canonicalize("").is_err());
}

#[test]
fn all_tracking_params_are_stripped() {
    let u = canonicalize(
        "https://x.dev/a?utm_source=1&utm_medium=2&utm_campaign=3&utm_term=4&utm_content=5&fbclid=6&gclid=7&mc_cid=8&mc_eid=9&ref=10&source=11&keep=yes",
    )
    .expect("url");
    assert_eq!(u.url, "https://x.dev/a?keep=yes");
}

#[test]
fn utm_with_uncommon_suffix_is_still_stripped() {
    let u = canonicalize("https://x.dev/a?utm_foo=bar").expect("url");
    assert_eq!(u.url, "https://x.dev/a");
}

#[test]
fn host_is_without_port() {
    let u = canonicalize("http://x.dev:8080/a").expect("url");
    assert_eq!(u.host, "x.dev");
}

#[test]
fn key_equals_url() {
    let u = canonicalize("https://x.dev/a?b=1").expect("url");
    assert_eq!(u.key, u.url);
}

// --- title_key ---

#[test]
fn title_key_lowercases_and_drops_stopwords() {
    let k = title_key("The Quick Brown Fox");
    assert_eq!(k, vec!["brown", "fox", "quick"]);
}

#[test]
fn title_key_drops_punctuation() {
    let k = title_key("Why Agents Fail: At Scale!");
    assert_eq!(k, vec!["agents", "fail", "scale", "why"]);
}

#[test]
fn title_key_empty_input_yields_empty_vec() {
    assert_eq!(title_key(""), Vec::<String>::new());
    assert_eq!(title_key("   "), Vec::<String>::new());
    assert_eq!(title_key("...---"), Vec::<String>::new());
}

#[test]
fn title_key_is_sorted_and_deduped() {
    let k = title_key("go go go");
    assert_eq!(k, vec!["go"]);
}

// --- titles_similar ---

#[test]
fn similar_titles_collide_despite_punctuation() {
    assert!(titles_similar(
        "Why Agents Fail: At Scale!",
        "why agents fail at scale"
    ));
    assert!(!titles_similar(
        "Why agents fail at scale",
        "A short history of SQLite"
    ));
}

#[test]
fn titles_similar_false_when_either_empty() {
    assert!(!titles_similar("", "something"));
    assert!(!titles_similar("something", ""));
    assert!(!titles_similar("", ""));
}

#[test]
fn titles_similar_identical_are_similar() {
    assert!(titles_similar("same title here", "same title here"));
}

#[test]
fn titles_similar_threshold_boundary() {
    // 9 tokens in A, 9 in B, intersection 8, union 10 -> 0.8 < 0.9 -> false
    let a = "a b c d e f g h i";
    let b = "a b c d e f g h z";
    assert!(!titles_similar(a, b));
}

// --- proptests ---

proptest! {
    #[test]
    fn canonicalization_is_idempotent(raw in "https?://[a-z]{3,10}\\.dev(/[a-z0-9-]{1,12}){0,3}") {
        let Ok(first) = canonicalize(&raw) else {
            return Ok(());
        };
        let second = canonicalize(&first.url).expect("canonical output must parse");
        prop_assert_eq!(first.key, second.key);
    }

    #[test]
    fn title_key_is_order_independent(a in "[A-Za-z ]{5,40}", b in "[A-Za-z ]{5,40}") {
        let ab = title_key(&format!("{a} {b}"));
        let ba = title_key(&format!("{b} {a}"));
        prop_assert_eq!(ab, ba);
    }
}

mod guess_medium {
    use lestuds_core::{url::guess_medium, Medium};

    #[test]
    fn video_hosts() {
        for url in [
            "https://www.youtube.com/watch?v=abc",
            "https://youtu.be/abc",
            "https://m.youtube.com/watch?v=abc",
            "https://vimeo.com/123",
            "https://www.twitch.tv/videos/1",
            "https://www.dailymotion.com/video/x1",
        ] {
            assert_eq!(guess_medium(url), Medium::Video, "{url}");
        }
    }

    #[test]
    fn course_hosts() {
        for url in [
            "https://www.coursera.org/learn/ml",
            "https://www.udemy.com/course/rust/",
            "https://www.edx.org/course/x",
            "https://www.skillshare.com/classes/x",
            "https://app.pluralsight.com/library/courses/x",
            "https://egghead.io/courses/x",
            "https://frontendmasters.com/courses/x",
            "https://www.linkedin.com/learning/some-course",
            "https://www.khanacademy.org/math",
            "https://www.masterclass.com/classes/x",
            "https://www.domestika.org/en/courses/1",
            "https://www.educative.io/courses/x",
            "https://www.datacamp.com/courses/x",
            "https://www.codecademy.com/learn/x",
            "udemy.com/course/rust",
        ] {
            assert_eq!(guess_medium(url), Medium::Course, "{url}");
        }
    }

    #[test]
    fn podcast_hosts_and_spotify_episodes() {
        for url in [
            "https://podcasts.apple.com/us/podcast/x/id123",
            "https://overcast.fm/+abc",
            "https://pocketcasts.com/podcast/x",
            "https://pca.st/episode/x",
            "https://castro.fm/episode/x",
            "https://open.spotify.com/episode/4rOoJ6Egrf8K2IrywzwOMk",
            "https://open.spotify.com/show/2MAi0BvDc6GTFvKFPXnkCL",
        ] {
            assert_eq!(guess_medium(url), Medium::Podcast, "{url}");
        }
    }

    #[test]
    fn spotify_music_and_apple_music_are_articles() {
        for url in [
            "https://open.spotify.com/track/x",
            "https://open.spotify.com/album/x",
            "https://music.apple.com/us/album/x",
        ] {
            assert_eq!(guess_medium(url), Medium::Article, "{url}");
        }
    }

    #[test]
    fn linkedin_outside_learning_and_lookalike_hosts_are_articles() {
        for url in [
            "https://www.linkedin.com/pulse/post",
            "https://www.linkedin.com/learningx",
            "https://notudemy.com/course",
        ] {
            assert_eq!(guess_medium(url), Medium::Article, "{url}");
        }
    }

    #[test]
    fn paper_hosts_and_pdfs() {
        for url in [
            "https://arxiv.org/abs/2401.00001",
            "https://export.arxiv.org/pdf/2401.00001",
            "https://doi.org/10.1000/xyz",
            "https://example.com/files/paper.PDF",
            "https://example.com/files/paper.pdf?download=1",
            "https://openreview.net/forum?id=x",
        ] {
            assert_eq!(guess_medium(url), Medium::Paper, "{url}");
        }
    }

    #[test]
    fn everything_else_is_an_article() {
        for url in [
            "https://example.com/post",
            "https://notyoutube.com/x",
            "https://example.com/pdf-guide",
            "not a url",
            "",
        ] {
            assert_eq!(guess_medium(url), Medium::Article, "{url}");
        }
    }

    #[test]
    fn bare_hosts_are_guessed_too() {
        assert_eq!(guess_medium("youtube.com/watch?v=1"), Medium::Video);
        assert_eq!(guess_medium("arxiv.org/abs/1"), Medium::Paper);
    }
}
