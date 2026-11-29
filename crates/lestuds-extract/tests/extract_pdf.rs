//! Integration tests for PDF extraction and bounded HTTP fetching.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::{self, Read};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use lestuds_core::reading_minutes;
use lestuds_extract::{
    extract, extract_pdf, ExtractError, FetchError, Fetched, Fetcher, HttpFetcher, Limits,
};
use printpdf::{
    BuiltinFont, Mm, Op, PdfDocument, PdfFontHandle, PdfPage, PdfSaveOptions, Point, Pt, TextItem,
};
use tiny_http::{Header, Request, Response, Server};

const PHRASE: &str = "lestuds fixture phrase";

/// Build a single-page PDF containing `phrase` at test time, using a built-in font so no
/// external font file (or binary fixture) is needed.
fn one_page_pdf(phrase: &str) -> Vec<u8> {
    let ops = vec![
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(20.0), Mm(270.0)),
        },
        Op::SetFont {
            font: PdfFontHandle::Builtin(BuiltinFont::Helvetica),
            size: Pt(12.0),
        },
        Op::SetLineHeight { lh: Pt(14.0) },
        Op::ShowText {
            items: vec![TextItem::Text(phrase.to_owned())],
        },
        Op::EndTextSection,
    ];
    let page = PdfPage::new(Mm(210.0), Mm(297.0), ops);
    PdfDocument::new("Fixture")
        .with_pages(vec![page])
        .save(&PdfSaveOptions::default(), &mut Vec::new())
}

/// Start a loopback-only server whose handler runs for every incoming request.
fn start_server<F>(handler: F) -> (String, Arc<Server>, thread::JoinHandle<()>)
where
    F: Fn(Request) + Send + Sync + 'static,
{
    let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
    let url = format!("http://{}", server.server_addr());
    let cloned = Arc::clone(&server);
    let handle = thread::spawn(move || {
        while let Ok(request) = cloned.recv() {
            handler(request);
        }
    });
    (url, server, handle)
}

fn stop_server(server: &Server, handle: thread::JoinHandle<()>) {
    server.unblock();
    handle.join().expect("server thread joins");
}

#[test]
fn pdf_text_is_extracted_for_search() {
    let bytes = one_page_pdf(PHRASE);
    let e = extract_pdf(&bytes).expect("pdf");
    assert!(e.text.contains(PHRASE), "text was {:?}", e.text);
    assert_eq!(e.est_minutes, reading_minutes(e.word_count));
    assert!(e.html.starts_with("<pre>"));
    assert!(e.html.ends_with("</pre>"));
    assert_eq!(e.title, "");
    assert_eq!(e.byline, None);
    assert_eq!(e.site, None);
}

#[test]
fn extract_dispatches_on_content_type() {
    let html = b"<html><head><title>T</title></head><body><p>Hello HTML world</p></body></html>";
    let from_html =
        extract(html, "text/html; charset=utf-8", "https://example.com/a").expect("html dispatch");
    assert!(from_html.text.contains("Hello HTML world"));
    assert_eq!(from_html.site.as_deref(), Some("example.com"));

    let pdf = one_page_pdf(PHRASE);
    let from_pdf =
        extract(&pdf, "application/pdf", "https://example.com/doc.pdf").expect("pdf dispatch");
    assert!(from_pdf.text.contains(PHRASE));

    assert_eq!(
        extract(html, "text/plain; charset=utf-8", "https://example.com/a"),
        Err(ExtractError::NoContent)
    );
    assert_eq!(
        extract(&pdf, "", "https://example.com/a"),
        Err(ExtractError::NoContent)
    );
}

#[test]
fn oversized_bodies_are_rejected_before_reading() {
    let (url, server, handle) = start_server(|request| {
        let _ = request.respond(Response::from_string("x".repeat(128)));
    });
    let limits = Limits {
        max_bytes: 16,
        timeout: Duration::from_secs(2),
    };
    let result = HttpFetcher::new().fetch(&url, &limits);
    stop_server(&server, handle);
    assert_eq!(result, Err(FetchError::TooLarge));
}

#[test]
fn http_fetcher_rejects_non_http_schemes() {
    let fetcher = HttpFetcher::new();
    let limits = Limits::default();
    assert_eq!(
        fetcher.fetch("file:///etc/passwd", &limits),
        Err(FetchError::UnsupportedScheme)
    );
    assert_eq!(
        fetcher.fetch("ftp://example.com/x", &limits),
        Err(FetchError::UnsupportedScheme)
    );
}

#[test]
fn http_fetcher_reports_404() {
    let (url, server, handle) = start_server(|request| {
        let _ = request.respond(Response::empty(404));
    });
    // Task 14 passes the fetcher as a trait object; make sure that compiles and works.
    let fetcher: &dyn Fetcher = &HttpFetcher::new();
    let result = fetcher.fetch(&url, &Limits::default());
    stop_server(&server, handle);
    assert_eq!(result, Err(FetchError::Status(404)));
}

#[test]
fn http_fetcher_reports_timeout() {
    let (url, server, handle) = start_server(|request| {
        // Accept the connection but never send headers within the client's budget.
        thread::sleep(Duration::from_millis(400));
        let _ = request.respond(Response::from_string("too late"));
    });
    let limits = Limits {
        max_bytes: 1024,
        timeout: Duration::from_millis(50),
    };
    let result = HttpFetcher::new().fetch(&url, &limits);
    stop_server(&server, handle);
    assert_eq!(result, Err(FetchError::Timeout));
}

#[test]
fn http_fetcher_follows_redirects_and_reports_final_url() {
    let (url, server, handle) = start_server(|request| {
        if request.url() == "/start" {
            let location =
                Header::from_bytes(&b"Location"[..], &b"/final"[..]).expect("location header");
            let _ = request.respond(Response::empty(302).with_header(location));
        } else {
            let content_type =
                Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                    .expect("content type header");
            let _ = request.respond(
                Response::from_string("<html><body><p>redirected body</p></body></html>")
                    .with_header(content_type),
            );
        }
    });
    let result = HttpFetcher::new().fetch(&format!("{url}/start"), &Limits::default());
    stop_server(&server, handle);
    let fetched = result.expect("fetch after redirect");
    assert_eq!(fetched.final_url, format!("{url}/final"));
    assert_eq!(fetched.content_type, "text/html; charset=utf-8");
    assert!(String::from_utf8_lossy(&fetched.body).contains("redirected body"));
}

struct SlowDrip(u8);

impl Read for SlowDrip {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.0 == 0 || buf.is_empty() {
            return Ok(0);
        }
        thread::sleep(Duration::from_millis(100));
        buf[0] = b'x';
        self.0 -= 1;
        Ok(1)
    }
}

#[test]
fn http_deadline_spans_redirect_and_slow_drip_body() {
    let (url, server, handle) = start_server(|request| {
        if request.url() == "/start" {
            thread::sleep(Duration::from_millis(350));
            let location = Header::from_bytes("Location", "/drip").expect("location");
            let _ = request.respond(Response::empty(302).with_header(location));
        } else {
            let _ = request.respond(Response::new(
                200.into(),
                vec![],
                SlowDrip(4),
                Some(4),
                None,
            ));
        }
    });
    let limits = Limits {
        timeout: Duration::from_millis(600),
        ..Limits::default()
    };
    let start = Instant::now();
    let result = HttpFetcher::new().fetch(&format!("{url}/start"), &limits);
    let elapsed = start.elapsed();
    stop_server(&server, handle);
    assert_eq!(result, Err(FetchError::Timeout));
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
}

#[test]
fn default_limits_are_five_megabytes_and_fifteen_seconds() {
    let limits = Limits::default();
    assert_eq!(limits.max_bytes, 5 * 1024 * 1024);
    assert_eq!(limits.timeout, Duration::from_secs(15));
}

#[test]
fn fetched_is_constructible_by_callers() {
    let fetched = Fetched {
        final_url: "https://example.com/".to_owned(),
        content_type: "text/html".to_owned(),
        body: vec![1, 2, 3],
    };
    assert_eq!(fetched.body.len(), 3);
}
