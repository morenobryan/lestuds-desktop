//! `lestuds serve` lifecycle: health, extraction, shutdown and port ownership.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tiny_http::{Header, Response, Server};

const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Served Article</title>
</head>
<body>
  <article>
    <h1>Served Article</h1>
    <p>The headless server claims the capture and extracts it for the CLI contract.</p>
  </article>
</body>
</html>"#;

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    listener.local_addr().expect("addr").port()
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into()
}

fn health(port: u16) -> bool {
    agent()
        .get(format!("http://127.0.0.1:{port}/api/v1/health"))
        .call()
        .is_ok_and(|response| response.status() == 200)
}

fn wait_for_health(port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if health(port) {
            return true;
        }
        thread::sleep(Duration::from_millis(25));
    }
    health(port)
}

fn spawn_serve(home: &std::path::Path, port: u16) -> Child {
    Command::new(env!("CARGO_BIN_EXE_lestuds"))
        .args(["serve", "--port", &port.to_string()])
        .env("LESTUDS_HOME", home)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn serve")
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return Some(status);
        }
        thread::sleep(Duration::from_millis(25));
    }
    None
}

fn stop_child(child: &mut Child, signal: &str) -> std::process::ExitStatus {
    let pid = child.id().to_string();
    Command::new("kill")
        .args([signal, &pid])
        .status()
        .expect("send signal");
    let Some(status) = wait_for_exit(child, Duration::from_secs(10)) else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("serve did not exit after {signal}");
    };
    status
}

fn bearer(home: &std::path::Path) -> String {
    let token = fs::read_to_string(home.join("token")).expect("token file");
    format!("Bearer {}", token.trim())
}

fn capture(port: u16, home: &std::path::Path, url: &str) -> serde_json::Value {
    let response = agent()
        .post(format!("http://127.0.0.1:{port}/api/v1/items"))
        .header("Authorization", bearer(home))
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "url": url, "title": "Served capture" }).to_string())
        .expect("capture request");
    assert_eq!(response.status(), 201);
    let mut response = response;
    let body = response.body_mut().read_to_string().expect("body");
    serde_json::from_str(&body).expect("json")
}

fn item(port: u16, home: &std::path::Path, id: &str) -> serde_json::Value {
    let response = agent()
        .get(format!("http://127.0.0.1:{port}/api/v1/items/{id}"))
        .header("Authorization", bearer(home))
        .call()
        .expect("item request");
    assert_eq!(response.status(), 200);
    let mut response = response;
    let body = response.body_mut().read_to_string().expect("body");
    serde_json::from_str(&body).expect("json")
}

struct ArticleServer {
    url: String,
    server: std::sync::Arc<Server>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ArticleServer {
    fn start() -> Self {
        let server = std::sync::Arc::new(Server::http("127.0.0.1:0").expect("article server"));
        let url = format!("http://{}", server.server_addr());
        let cloned = std::sync::Arc::clone(&server);
        let thread = thread::spawn(move || {
            while let Ok(request) = cloned.recv() {
                let content_type =
                    Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                        .expect("content type");
                let _ = request.respond(Response::from_string(ARTICLE).with_header(content_type));
            }
        });
        Self {
            url,
            server,
            thread: Some(thread),
        }
    }
}

impl Drop for ArticleServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn serve_starts_health_extracts_and_shuts_down_on_sigint() {
    let home = tempfile::tempdir().expect("tempdir");
    let article = ArticleServer::start();
    let port = free_port();
    let mut child = spawn_serve(home.path(), port);

    assert!(
        wait_for_health(port, Duration::from_secs(10)),
        "serve must answer /health"
    );

    let id = capture(port, home.path(), &format!("{}/served", article.url));
    let id = id["id"].as_str().expect("item id").to_owned();

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut status = String::new();
    while Instant::now() < deadline {
        status = item(port, home.path(), &id)["extraction_status"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if status == "ok" {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(status, "ok", "the headless worker must extract the capture");

    let status = stop_child(&mut child, "-INT");
    assert!(status.success(), "SIGINT must be a clean exit: {status}");
    assert!(
        !health(port),
        "the listener must be closed after the clean shutdown"
    );
}

#[test]
fn serve_port_is_persisted_so_cli_transport_uses_the_effective_port() {
    let home = tempfile::tempdir().expect("tempdir");
    let port = free_port();
    let mut child = spawn_serve(home.path(), port);
    assert!(
        wait_for_health(port, Duration::from_secs(10)),
        "serve must answer /health"
    );

    let stored = lestuds_store::Config::load(home.path()).expect("config");
    assert_eq!(
        stored.port, port,
        "serve --port must persist the effective port for the CLI transport probe"
    );

    let output = Command::new(env!("CARGO_BIN_EXE_lestuds"))
        .args(["add", "--no-fetch", "http://127.0.0.1:1/cli-port"])
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run CLI add");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    stop_child(&mut child, "-INT");
}

#[test]
fn serve_shuts_down_on_sigterm_and_closes_the_listener() {
    let home = tempfile::tempdir().expect("tempdir");
    let port = free_port();
    let mut child = spawn_serve(home.path(), port);
    assert!(
        wait_for_health(port, Duration::from_secs(10)),
        "serve must answer /health before SIGTERM"
    );

    let status = stop_child(&mut child, "-TERM");
    assert!(status.success(), "SIGTERM must be a clean exit: {status}");
    assert!(!health(port), "SIGTERM must close the listener");
}

#[test]
fn a_second_serve_on_the_same_port_fails_and_leaves_the_first_healthy() {
    let home = tempfile::tempdir().expect("tempdir");
    let port = free_port();
    let mut first = spawn_serve(home.path(), port);
    assert!(
        wait_for_health(port, Duration::from_secs(10)),
        "first serve must answer /health"
    );

    let mut second = Command::new(env!("CARGO_BIN_EXE_lestuds"))
        .args(["serve", "--port", &port.to_string()])
        .env("LESTUDS_HOME", home.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn second serve");
    let Some(status) = wait_for_exit(&mut second, Duration::from_secs(10)) else {
        let _ = second.kill();
        let _ = second.wait();
        panic!("a duplicate serve did not exit within the timeout");
    };
    assert!(!status.success(), "a duplicate serve must fail");
    let mut stderr = String::new();
    if let Some(mut pipe) = second.stderr.take() {
        use std::io::Read as _;
        pipe.read_to_string(&mut stderr).expect("read stderr");
    }
    assert!(
        stderr.contains("could not bind") || stderr.contains("127.0.0.1"),
        "stderr must explain the bind conflict: {stderr}"
    );
    assert!(health(port), "the first server must stay healthy");

    stop_child(&mut first, "-INT");
}
