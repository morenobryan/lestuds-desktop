//! Characterization of `extract_html` over every fixture plus a corpus of tricky inputs.
//!
//! The golden file records the complete `Extracted` value for each case, so a refactor of
//! the extraction pipeline can be proven byte-identical. Regenerate it deliberately with
//! `UPDATE_CHARACTERIZATION=1 cargo test -p lestuds-extract --test characterization`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines
)]

use std::fmt::Write as _;
use std::path::PathBuf;

use lestuds_extract::extract_html;

const BASE: &str = "https://example.com/blog/post";

fn wrap(body: &str) -> Vec<u8> {
    format!(
        "<!DOCTYPE html><html><head><title>Case</title>\
         <meta name=\"author\" content=\"A. Writer\">\
         <meta property=\"og:description\" content=\" A  short\n summary \"></head>\
         <body><article><h1>Case</h1>{body}</article></body></html>"
    )
    .into_bytes()
}

fn long_text() -> String {
    "The quick brown fox jumps over the lazy dog while reading a long enough paragraph. ".repeat(8)
}

fn corpus() -> Vec<(String, Vec<u8>, &'static str)> {
    let mut cases: Vec<(String, Vec<u8>, &'static str)> = vec![
        (
            "fixture article".into(),
            include_bytes!("fixtures/article.html").to_vec(),
            "https://example.com/post",
        ),
        (
            "fixture empty".into(),
            include_bytes!("fixtures/empty.html").to_vec(),
            "https://example.com/post",
        ),
    ];
    let long = long_text();
    let bodies: &[(&str, String)] = &[
        (
            "tracking pixels",
            format!(
                "<p>{long}</p>\
                 <img width=\"1\" height=\"1\" src=\"/px.gif\" alt=\"pixel\">\
                 <img src=\"https://cdn.example.com/Tracking/beacon.png\">\
                 <img src=\"/img/TRACKING-pixel.gif\" alt=\"x\">\
                 <img width=\"1\" src=\"/one-wide.png\" alt=\"kept\">\
                 <img height=\"1\" src=\"/one-high.png\" alt=\"kept\">\
                 <img width=\"1\" height=\"1\">\
                 <img width=\"10\" height=\"20\" src=\"/real.png\" alt=\"real\" title=\"t\" class=\"c\">\
                 <p>after <img src=\"x/tracking.gif\"> inline <img src=\"y.png\" width=\"1\" height=\"1\"> done</p>\
                 <a href=\"/l\"><img width=\"1\" height=\"1\" src=\"/p.gif\"></a>\
                 <a href=\"/m\"><img width=\"1\" height=\"1\" src=\"/p.gif\">link text</a>"
            ),
        ),
        (
            "bad scheme tracking",
            format!(
                "<p>{long}</p><img src=\"data:image/gif;base64,tracking\" alt=\"d\">\
                 <img src=\"javascript:tracking()\" alt=\"j\"><img src=\"ftp://h/tracking.gif\">"
            ),
        ),
        (
            "attribute oddities",
            format!(
                "<p>{long}</p><img src=\"/a?x=1&amp;y=2&quot;z\" alt='say \"hi\" &amp; <b>' width=\"1\" height=\"2\">\
                 <img alt=\"dup\" alt=\"second\" src=\"/dup.png\" src=\"/dup2.png\">\
                 <img SRC=\"/UP.png\" ALT=\"UP\" WIDTH=\"1\" HEIGHT=\"1\">"
            ),
        ),
        (
            "pre and entities",
            format!(
                "<p>{long}</p><pre>\n\nline one &lt;tag&gt; &amp; more\n  indented\n</pre>\
                 <pre>\nsingle leading newline</pre><pre>no newline</pre>\
                 <p>nbsp&nbsp;here &copy; &#8212; caf\u{e9} \u{1F600} &lt;&gt;&amp;</p>\
                 <code>a &amp;&amp; b</code>"
            ),
        ),
        (
            "links",
            format!(
                "<p>{long}</p>\
                 <a href=\"../up\">up</a><a href=\"//cdn.example.org/x\">scheme-rel</a>\
                 <a href=\"#frag\">frag</a><a href=\"?q=1\">query</a>\
                 <a href=\"mailto:a@b.c\">mail</a><a href=\"javascript:alert(1)\">js</a>\
                 <a href=\"HTTPS://UPPER.example/Path\">upper</a>\
                 <a href=\"/sp ace/é\">space</a><a>no href</a>"
            ),
        ),
        (
            "structure",
            format!(
                "<p>{long}</p><ul><li>one<ul><li>nested</li></ul></li><li>two</li></ul>\
                 <ol><li>a</li></ol><blockquote><p>quote</p></blockquote>\
                 <table><tr><td>cell</td><td>two</td></tr></table>\
                 <hr><p>br<br>break</p><h2>Heading</h2><h6>Six</h6>\
                 <!-- a comment --><script>evil()</script><style>p{{}}</style>\
                 <p>unclosed <em>em <strong>strong</p><div><span>span text</span></div>"
            ),
        ),
        (
            "noscript and picture",
            format!(
                "<p>{long}</p><noscript><img src=\"/tracking.gif\"></noscript>\
                 <picture><source srcset=\"a.webp\"><img src=\"/pic.png\" alt=\"pic\"></picture>\
                 <figure><img src=\"/fig.png\"><figcaption>cap</figcaption></figure>"
            ),
        ),
    ];
    for (name, body) in bodies {
        cases.push(((*name).to_owned(), wrap(body), BASE));
    }
    // A base whose host or path mentions "tracking" must not affect relative images.
    cases.push((
        "base mentions tracking".into(),
        wrap(&format!(
            "<p>{}</p><img src=\"/pic.png\" alt=\"ok\"><img width=\"1\" height=\"1\" src=\"/p.gif\">",
            long_text()
        )),
        "https://tracking.example.com/tracking/post",
    ));

    let raw: &[(&str, &[u8])] = &[
        (
            "short article retries without class hints",
            b"<html><body><div class=\"sidebar-container\"><p>Short real article text that readability may discard.</p><img width=\"1\" height=\"1\" src=\"/t.gif\"></div><div class=\"comment\"><p>Other</p></div></body></html>",
        ),
        (
            "no article falls back to body",
            b"<html><head><title>Fallback Title</title></head><body><div>just a div <img src=\"/tracking.gif\"> with text</div></body></html>",
        ),
        (
            "uppercase whole document tags",
            b"<HTML><HEAD><TITLE>Upper</TITLE></HEAD><BODY><P>Upper case body text only.</P></BODY></HTML>",
        ),
        (
            "plain fragment no document",
            b"<p>Only a fragment, no html or body tags at all.</p>",
        ),
        (
            "invalid utf8",
            b"<html><body><article><h1>Bad \xff\xfe bytes</h1><p>Text \xf0\x90\x80 broken \xc3 sequence here and more.</p></article></body></html>",
        ),
        ("whitespace only", b"   \n\t  "),
        ("empty bytes", b""),
        (
            "article tag mentions html in text",
            b"<html><body><article><h1>HTML</h1><p>Talking about the &lt;html&gt; and &lt;body&gt; tags and &lt;head&gt; in prose, which is not a document.</p></article></body></html>",
        ),
    ];
    for (name, bytes) in raw {
        cases.push(((*name).to_owned(), bytes.to_vec(), BASE));
    }
    cases
}

fn render() -> String {
    let mut out = String::new();
    for (name, bytes, base) in corpus() {
        writeln!(out, "=== {name} (base {base}) ===").unwrap();
        match extract_html(&bytes, base) {
            Ok(extracted) => writeln!(out, "{extracted:#?}").unwrap(),
            Err(error) => writeln!(out, "error: {error:?}").unwrap(),
        }
    }
    out
}

#[test]
fn extraction_output_is_byte_identical_to_the_golden_file() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/characterization.txt");
    let actual = render();
    if std::env::var_os("UPDATE_CHARACTERIZATION").is_some() {
        std::fs::write(&path, &actual).expect("write golden");
        return;
    }
    let expected = std::fs::read_to_string(&path).expect("golden file");
    assert!(
        actual == expected,
        "extraction output changed; diff the output against {}",
        path.display()
    );
}
