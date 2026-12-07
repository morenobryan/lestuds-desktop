//! URL canonicalization and title similarity for duplicate detection.
//!
//! `canonicalize` produces a deterministic identity for every captured URL so
//! that the same article reached from different sources collides on the same
//! key. `title_key` and `titles_similar` give suggestion dedup a normalised
//! token comparison based on Jaccard overlap.

use std::collections::BTreeSet;
use std::fmt;

use url::Url;

use crate::item::Medium;

/// Errors that can occur while canonicalizing a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlError {
    /// The input could not be parsed as a URL.
    Unparsable(String),
    /// The scheme is not `http` or `https`.
    UnsupportedScheme(String),
    /// The URL has no host (required for `http`/`https`).
    MissingHost,
}

impl fmt::Display for UrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unparsable(detail) => write!(f, "invalid URL: {detail}"),
            Self::UnsupportedScheme(scheme) => {
                write!(f, "unsupported scheme: {scheme}")
            }
            Self::MissingHost => f.write_str("URL is missing a host"),
        }
    }
}

impl std::error::Error for UrlError {}

/// A URL reduced to its canonical form for identity and dedup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalUrl {
    /// The canonical URL string (identical to `key`).
    pub url: String,
    /// The dedup key; equal to `url`.
    pub key: String,
    /// The canonical host without port.
    pub host: String,
}

/// Query parameter names that are always tracking noise and must be stripped.
const TRACKING_EXACT: &[&str] = &["fbclid", "gclid", "mc_cid", "mc_eid", "ref", "source"];

/// Return whether a query parameter name is a known tracker.
fn is_tracking(name: &str) -> bool {
    name.starts_with("utm_") || TRACKING_EXACT.contains(&name)
}

/// Reduce a raw URL string to its canonical form.
///
/// Only `http` and `https` schemes are accepted. The result drops credentials,
/// fragments, default ports, tracking query parameters and trailing slashes on
/// non-root paths while preserving path case and `url` crate percent-encoding
/// normalisation. Remaining query pairs are sorted by name then value.
///
/// # Errors
///
/// Returns [`UrlError`] when the input is not a parseable URL, uses an
/// unsupported scheme, or has no host.
pub fn canonicalize(raw: &str) -> Result<CanonicalUrl, UrlError> {
    let mut parsed = Url::parse(raw).map_err(|e| UrlError::Unparsable(e.to_string()))?;

    let scheme = parsed.scheme().to_owned();
    if scheme != "http" && scheme != "https" {
        return Err(UrlError::UnsupportedScheme(scheme));
    }

    let host = parsed
        .host_str()
        .ok_or(UrlError::MissingHost)?
        .to_ascii_lowercase();

    // Drop credentials.
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);

    // Drop fragment.
    parsed.set_fragment(None);

    // Drop default ports (80 for http, 443 for https).
    let default_port: u16 = if scheme == "http" { 80 } else { 443 };
    let current_port = parsed.port_or_known_default();
    match current_port {
        Some(p) if p == default_port => {
            let _ = parsed.set_port(None);
        }
        Some(p) => {
            let _ = parsed.set_port(Some(p));
        }
        None => {}
    }

    // Drop all trailing slashes so the stored URL is itself canonical.
    let path = parsed.path().to_owned();
    if path.len() > 1 && path.ends_with('/') {
        parsed.set_path(path.trim_end_matches('/'));
    }

    // Filter tracking query params, then sort remaining by (name, value).
    let mut pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| !is_tracking(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    pairs.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));

    if pairs.is_empty() {
        parsed.set_query(None);
    } else {
        let mut serializer = parsed.query_pairs_mut();
        serializer.clear();
        for (k, v) in &pairs {
            serializer.append_pair(k, v);
        }
    }

    let url_string = parsed.as_str().to_owned();

    Ok(CanonicalUrl {
        url: url_string.clone(),
        key: url_string,
        host,
    })
}

/// English stopwords removed from title tokens.
const STOPWORDS: &[&str] = &[
    "a", "an", "the", "of", "to", "and", "or", "in", "on", "for", "with", "at", "by", "from", "is",
    "are", "was", "were", "be", "been",
];

fn is_stopword(word: &str) -> bool {
    STOPWORDS.contains(&word)
}

/// Normalise a title into a sorted, deduplicated list of significant tokens.
///
/// The input is lowercased, non-alphanumeric characters are mapped to spaces,
/// stopwords are dropped, and the remaining tokens are sorted and deduplicated.
/// An empty or all-stopword input yields an empty `Vec`.
#[must_use]
pub fn title_key(title: &str) -> Vec<String> {
    let lower = title.to_lowercase();
    let mut tokens: Vec<String> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !is_stopword(w))
        .map(ToOwned::to_owned)
        .collect();
    tokens.sort();
    tokens.dedup();
    tokens
}

/// Return whether two titles are similar by Jaccard token overlap ≥ 0.9.
///
/// Similarity is computed over the token sets produced by [`title_key`].
/// Returns `false` when either title produces an empty token set.
#[must_use]
pub fn titles_similar(a: &str, b: &str) -> bool {
    let set_a: BTreeSet<String> = title_key(a).into_iter().collect();
    let set_b: BTreeSet<String> = title_key(b).into_iter().collect();

    if set_a.is_empty() || set_b.is_empty() {
        return false;
    }

    let intersection = set_a.intersection(&set_b).count();
    let union = set_a.union(&set_b).count();

    // 10 * |A ∩ B| >= 9 * |A ∪ B| is equivalent to Jaccard >= 0.9 in integers.
    10 * intersection >= 9 * union
}

/// Hosts (and their subdomains) that serve video.
const VIDEO_HOSTS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "vimeo.com",
    "twitch.tv",
    "dailymotion.com",
];

/// Hosts (and their subdomains) that serve academic papers.
const PAPER_HOSTS: &[&str] = &["arxiv.org", "doi.org", "openreview.net"];

/// Hosts (and their subdomains) that sell or host courses.
const COURSE_HOSTS: &[&str] = &[
    "coursera.org",
    "udemy.com",
    "edx.org",
    "skillshare.com",
    "pluralsight.com",
    "egghead.io",
    "frontendmasters.com",
    "khanacademy.org",
    "masterclass.com",
    "domestika.org",
    "educative.io",
    "datacamp.com",
    "codecademy.com",
];

/// Hosts (and their subdomains) that serve podcasts. Spotify is matched by path instead,
/// since most of it is music.
const PODCAST_HOSTS: &[&str] = &[
    "podcasts.apple.com",
    "overcast.fm",
    "pocketcasts.com",
    "pca.st",
    "castro.fm",
    "castbox.fm",
    "podbean.com",
    "podcastaddict.com",
];

/// Guess the medium of a link from its host and path.
///
/// Video hosts are `Video`, podcast apps (and Spotify episodes and shows) are `Podcast`,
/// course platforms are `Course`, PDFs and paper hosts are `Paper`, everything else
/// (including unparsable input) is `Article`.
///
/// A bare host such as `youtube.com/watch?v=1` is treated as `https`.
#[must_use]
pub fn guess_medium(raw: &str) -> Medium {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed)
        .ok()
        .filter(Url::has_host)
        .or_else(|| Url::parse(&format!("https://{trimmed}")).ok());
    let Some(url) = parsed else {
        return Medium::Article;
    };
    let Some(host) = url.host_str() else {
        return Medium::Article;
    };
    let host = host.to_ascii_lowercase();
    let on = |hosts: &[&str]| {
        hosts
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    };
    let linkedin_learning = on(&["linkedin.com"])
        && (url.path() == "/learning" || url.path().to_ascii_lowercase().starts_with("/learning/"));
    let path = url.path().to_ascii_lowercase();
    let spotify_podcast =
        on(&["open.spotify.com"]) && (path.starts_with("/episode/") || path.starts_with("/show/"));
    if on(VIDEO_HOSTS) {
        Medium::Video
    } else if on(PODCAST_HOSTS) || spotify_podcast {
        Medium::Podcast
    } else if on(COURSE_HOSTS) || linkedin_learning {
        Medium::Course
    } else if on(PAPER_HOSTS) || url.path().to_ascii_lowercase().ends_with(".pdf") {
        Medium::Paper
    } else {
        Medium::Article
    }
}
