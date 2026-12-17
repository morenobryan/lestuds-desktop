//! Finding the real source of an image before the page is sanitized.
//!
//! Lazy-loading pages leave `src` empty or pointing at a placeholder and keep the picture's
//! address in a `data-*` attribute, a `srcset`, or a sibling `<source>`. The sanitizer keeps
//! only `src`, so the real address is moved there first.

use ego_tree::{NodeId, NodeRef};
use scraper::node::Element;
use scraper::{Html, Node};

/// Attributes lazy-loading scripts read the picture's address from, most common first.
const LAZY_SRC: &[&str] = &["data-src", "data-lazy-src", "data-original"];

/// Attributes holding a list of candidate sizes, the page's own first.
const SRCSETS: &[&str] = &["srcset", "data-srcset", "data-lazy-srcset"];

/// Point every `<img>` whose `src` is missing or a placeholder at its real picture.
pub fn resolve_sources(doc: &mut Html) {
    let resolved: Vec<(NodeId, String)> = doc
        .tree
        .nodes()
        .filter_map(|node| {
            let img = node.value().as_element().filter(|el| el.name() == "img")?;
            let src = real_source(node, img)?;
            (img.attr("src") != Some(src.as_str())).then_some((node.id(), src))
        })
        .collect();
    for (id, src) in resolved {
        if let Some(mut node) = doc.tree.get_mut(id) {
            if let Node::Element(el) = node.value() {
                set_src(el, &src);
            }
        }
    }
}

/// The best address for an image: a lazy attribute, then a usable `src`, then the largest
/// `srcset` candidate on the image or on its `<picture>`.
fn real_source(node: NodeRef<'_, Node>, img: &Element) -> Option<String> {
    let usable = |name: &str| {
        img.attr(name)
            .map(str::trim)
            .filter(|value| is_fetchable(value))
            .map(ToOwned::to_owned)
    };
    LAZY_SRC
        .iter()
        .find_map(|name| usable(name))
        .or_else(|| usable("src"))
        .or_else(|| largest_in(img))
        .or_else(|| {
            node.parent()
                .filter(|parent| {
                    parent
                        .value()
                        .as_element()
                        .is_some_and(|el| el.name() == "picture")
                })?
                .children()
                .filter_map(|sibling| sibling.value().as_element())
                .filter(|el| el.name() == "source")
                .find_map(largest_in)
        })
}

fn largest_in(el: &Element) -> Option<String> {
    SRCSETS
        .iter()
        .filter_map(|name| el.attr(name))
        .find_map(largest_candidate)
}

/// An address rather than inline data or nothing at all.
fn is_fetchable(value: &str) -> bool {
    !value.is_empty()
        && !value
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
}

/// The largest candidate of a `srcset`. An address may itself contain commas (Substack's do),
/// so it runs to the next whitespace and only its trailing commas separate candidates.
fn largest_candidate(srcset: &str) -> Option<String> {
    let mut best: Option<(f64, &str)> = None;
    let mut rest = srcset;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            break;
        }
        let (token, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let url = token.trim_end_matches(',');
        let descriptor = if url.len() == token.len() {
            let (descriptor, next) = after.split_once(',').unwrap_or((after, ""));
            rest = next;
            descriptor.trim()
        } else {
            rest = after;
            ""
        };
        let size = descriptor
            .trim_end_matches(['w', 'x'])
            .parse::<f64>()
            .unwrap_or(1.0);
        if is_fetchable(url) && best.is_none_or(|(largest, _)| size > largest) {
            best = Some((size, url));
        }
    }
    best.map(|(_, url)| url.to_owned())
}

/// Set `src`, renaming a copy of an existing attribute's name when there is none to overwrite.
fn set_src(el: &mut Element, src: &str) {
    if let Some((_, value)) = el.attrs.iter_mut().find(|(name, _)| &*name.local == "src") {
        *value = src.into();
        return;
    }
    if let Some((mut name, _)) = el.attrs.first().cloned() {
        name.local = "src".into();
        el.attrs.push((name, src.into()));
    }
}

#[cfg(test)]
mod tests {
    use super::largest_candidate;

    #[test]
    fn srcset_picks_the_largest_and_keeps_commas_inside_addresses() {
        assert_eq!(
            largest_candidate("/a.png 424w, /b,c_limit,f_auto/x.png 1456w, /c.png 848w").as_deref(),
            Some("/b,c_limit,f_auto/x.png")
        );
        assert_eq!(
            largest_candidate("/a.png, /b.png 2x").as_deref(),
            Some("/b.png")
        );
        assert_eq!(largest_candidate("data:image/gif;base64,AA 1w"), None);
        assert_eq!(largest_candidate(" , "), None);
    }
}
