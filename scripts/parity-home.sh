#!/usr/bin/env bash
# parity-home.sh <dir> [port]
#
# Seed a throwaway Lestuds home so the GPUI and SwiftUI apps can be screenshotted
# against identical data. Everything goes through the `lestuds` CLI (direct mode for
# captures, the CLI's own HTTP path for suggest/audit against a headless `serve`);
# nothing writes SQLite directly. Run the app with LESTUDS_HOME=<dir> afterwards;
# its API port is the one written to <dir>/config.json (default 8799).
#
# Seeds:
#   - lanes Systems, Design, Craft (Craft added last)
#   - 8 queued items across article, paper, video, book and project, all with estimates
#   - 3 inbox items, one still pending extraction (captured with --no-fetch)
#   - an article ("How Rust Async Really Works") with extracted content, fetched from a
#     local python3 http.server (stopped before the script exits)
#   - one pending suggestion (Systems) and one pending delete verdict (Systems),
#     produced by a hook script at <dir>/hooks/freshness.py through `suggest`/`audit`
#
# GAPS: the CLI has no commands for these, and the script never touches SQLite:
#   - focusing a lane (no lane is focused)
#   - progress: no item is "reading", so there is no reading article at 35%
#   - book total pages: the book has an estimate only
#   - project notes: the project has none
#
# Safety: refuses Bryan's real homes (Application Support/lestuds and lestuds-dev, and
# anything inside or containing them), a non-empty <dir> without the marker file
# .lestuds-parity-home, and ports 8765/8766. A <dir> that has the marker is wiped and
# reseeded. The config port is written before any CLI call, and the script refuses to
# start if something already answers on that port (the CLI would talk to it).
#
# Env: LESTUDS_BIN overrides the CLI binary (default: target/debug/lestuds, built on demand).
set -euo pipefail

MARKER=.lestuds-parity-home
die() { echo "parity-home: $*" >&2; exit 1; }

[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: parity-home.sh <dir> [port]"
DIR_ARG=$1
PORT=${2:-8799}

case $PORT in ''|*[!0-9]*) die "port must be a number: $PORT" ;; esac
[ "$PORT" -ge 1024 ] && [ "$PORT" -le 65535 ] || die "port out of range: $PORT"
{ [ "$PORT" -ne 8765 ] && [ "$PORT" -ne 8766 ]; } || die "port $PORT belongs to the real apps"
[ -n "$DIR_ARG" ] || die "empty dir"

REPO=$(cd "$(dirname "$0")/.." && pwd)
realp() { python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$1"; }
DIR=$(realp "$DIR_ARG")

# Real-home guard, case-insensitive (APFS), in both directions.
lc() { printf '%s' "$1" | tr '[:upper:]' '[:lower:]'; }
for real in lestuds lestuds-dev; do
  r=$(lc "$(realp "$HOME/Library/Application Support/$real")")
  d=$(lc "$DIR")
  case "$d/" in "$r"/*) die "refusing: $DIR is inside the real home $r" ;; esac
  case "$r/" in "$d"/*) die "refusing: $DIR contains the real home $r" ;; esac
done
[ "$DIR" != "/" ] || die "refusing /"

if [ -e "$DIR" ]; then
  [ -d "$DIR" ] || die "$DIR is not a directory"
  if [ -n "$(ls -A "$DIR")" ] && [ ! -f "$DIR/$MARKER" ]; then
    die "refusing: $DIR is not empty and has no $MARKER marker"
  fi
fi

BIN=${LESTUDS_BIN:-$REPO/target/debug/lestuds}
if [ ! -x "$BIN" ]; then
  (cd "$REPO" && cargo build -q -p lestuds-cli) || die "could not build lestuds-cli"
fi
[ -x "$BIN" ] || die "no CLI binary at $BIN"

PIDS=()
cleanup() {
  for pid in ${PIDS[@]+"${PIDS[@]}"}; do kill "$pid" 2>/dev/null || true; done
  for pid in ${PIDS[@]+"${PIDS[@]}"}; do wait "$pid" 2>/dev/null || true; done
}
trap cleanup EXIT

health() { curl -s --noproxy '*' -m 1 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$1/api/v1/health" 2>/dev/null || true; }
port_busy() { python3 -c 'import socket,sys
s=socket.socket(); s.settimeout(0.5)
sys.exit(0 if s.connect_ex(("127.0.0.1",int(sys.argv[1])))==0 else 1)' "$1"; }

port_busy "$PORT" && die "something already listens on 127.0.0.1:$PORT; pick another port"

# Fresh home: wipe our own previous run, then write the marker and config FIRST.
if [ -e "$DIR" ]; then
  find "$DIR" -mindepth 1 -maxdepth 1 -exec rm -rf {} +
fi
mkdir -p "$DIR/fixtures" "$DIR/hooks"
: > "$DIR/$MARKER"
cat > "$DIR/config.json" <<JSON
{
  "port": $PORT,
  "auto_file_captures": false,
  "default_section_id": null,
  "paired_origins": [],
  "section_commands": {},
  "allow_review_actions": false,
  "reader_font_size": "m",
  "reader_line_width": "medium",
  "calendar_awareness": false
}
JSON
export LESTUDS_HOME="$DIR"
lestuds() { "$BIN" "$@"; }

# Verify the CLI resolves this home and port: a throwaway `list` must create its
# database under $DIR, and config.json must still carry our port.
lestuds list >/dev/null
ls "$DIR"/*.db >/dev/null 2>&1 || die "CLI did not use $DIR"
grep -q "\"port\": $PORT" "$DIR/config.json" || die "config port was changed unexpectedly"

# ---- fixtures served over loopback ------------------------------------------------
python3 - "$DIR/fixtures" <<'PY'
import sys, pathlib
out = pathlib.Path(sys.argv[1])
paras = [
 "Asynchronous code looks like a straight line but runs as a state machine. Each await point is a place where the function can pause, hand control back, and later resume with its locals intact.",
 "The compiler turns every async function into a struct holding its suspended state. Polling that struct advances it to the next await, and a waker tells the executor when polling again is worthwhile.",
 "Executors are less magical than they sound. A queue of ready tasks, a reactor that watches file descriptors, and a loop that connects the two are enough to run real services.",
 "Cancellation is simply dropping a future. Everything it owned is released at the point where it was suspended, which is why cleanup code belongs in destructors rather than after an await.",
 "Backpressure is where most designs earn their keep. Bounded channels, semaphores and explicit budgets keep a fast producer from burying a slow consumer.",
 "Reading the standard library's Future trait once, slowly, repays the time. Everything else in the ecosystem is a careful application of that one small interface.",
]
def page(title, byline, body, rich=False):
    extra = ""
    if rich:
        extra = ("<h2>Why it matters</h2><blockquote><p>A future is a value that describes work not yet done.</p></blockquote>"
                 "<ul><li>State machines instead of stacks</li><li>Wakers instead of threads</li><li>Budgets instead of hope</li></ul>"
                 "<h2>Where to go next</h2><p>Write a tiny executor by hand. It takes an afternoon and removes the mystery for good.</p>")
    return ("<!doctype html><html><head><meta charset=utf-8><title>%s</title>"
            "<meta name=author content=\"%s\"></head><body><article><h1>%s</h1><p class=byline>By %s</p>%s%s</article></body></html>"
            % (title, byline, title, byline, "".join("<p>%s</p>" % p for p in body), extra))
pages = {
 "rust-async.html": ("How Rust Async Really Works", "Ada Okafor", paras, True),
 "storage.html": ("Scalable Log-Structured Storage", "R. Lindqvist", paras[:4], False),
 "local-first.html": ("Local-first Software", "M. Kleppmann", paras[1:5], False),
 "legacy-sql.html": ("Legacy SQL Tuning Notes", "Anon", paras[:3], False),
 "everyday.html": ("The Design of Everyday Things", "D. Norman", paras[2:6], False),
 "rhythm.html": ("Spacing and Rhythm in Interfaces", "Ines Duarte", paras[:4], False),
 "tiny-db.html": ("Build a Tiny Database", "Sam Reyes", paras[1:5], False),
 "joinery.html": ("Hand-made Joinery", "Ola Berg", paras[:4], False),
 "cognitive-load.html": ("Why Cognitive Load Matters", "Priya Nair", paras[:5], False),
 "quiet-ui.html": ("Notes on Quiet UI", "Jun Park", paras[1:5], False),
}
for name, (t, b, body, rich) in pages.items():
    (out / name).write_text(page(t, b, body, rich))
PY

FIX_PORT=
for _ in 1 2 3 4 5 6; do
  cand=$(python3 -c 'import socket
s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
  case $cand in "$PORT"|8765|8766) continue ;; esac
  python3 -m http.server "$cand" --bind 127.0.0.1 --directory "$DIR/fixtures" >/dev/null 2>&1 &
  pid=$!
  sleep 0.4
  if kill -0 "$pid" 2>/dev/null && [ "$(curl -s --noproxy '*' -m 2 -o /dev/null -w '%{http_code}' "http://127.0.0.1:$cand/rust-async.html")" = 200 ]; then
    PIDS+=("$pid"); FIX_PORT=$cand; break
  fi
  kill "$pid" 2>/dev/null || true
done
[ -n "$FIX_PORT" ] || die "could not start the fixture server"
U="http://127.0.0.1:$FIX_PORT"

# ---- seed through the CLI (direct mode: no API is listening on $PORT) -------------
add() { lestuds add "$@" >/dev/null || die "lestuds add failed: $*"; }
add "$U/rust-async.html"  --title "How Rust Async Really Works"       --medium article --est 25  --section Systems
add "$U/storage.html"     --title "Scalable Log-Structured Storage"   --medium paper   --est 45  --section Systems
add "$U/local-first.html" --title "Talk: Local-first Software"        --medium video   --est 40  --section Systems
add "$U/legacy-sql.html"  --title "Outdated: Legacy SQL Tuning Notes" --medium article --est 15  --section Systems
add "$U/everyday.html"    --title "The Design of Everyday Things"     --medium book    --est 300 --section Design
add "$U/rhythm.html"      --title "Spacing and Rhythm in Interfaces"  --medium article --est 12  --section Design
add "$U/tiny-db.html"     --title "Build a Tiny Database"             --medium project --est 600 --section Craft
add "$U/joinery.html"     --title "Hand-made Joinery"                 --medium video   --est 20  --section Craft
add "$U/cognitive-load.html" --title "Why Cognitive Load Matters"
add "$U/quiet-ui.html"       --title "Notes on Quiet UI" --medium article
add "https://example.invalid/unfetched-draft" --title "A Draft Link Waiting to Be Fetched" --no-fetch

# ---- freshness hook, then suggest/audit through a headless serve ------------------
cat > "$DIR/hooks/freshness.py" <<'PY'
#!/usr/bin/env python3
"""Section command: files one suggestion (refresh) or one delete verdict (audit)."""
import json, os, sys, urllib.request

base = os.environ["LESTUDS_API_URL"].rstrip("/")
headers = {"Authorization": "Bearer " + os.environ["LESTUDS_TOKEN"], "Content-Type": "application/json"}
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

def call(method, path, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(base + path, data=data, headers=headers, method=method)
    with opener.open(req, timeout=10) as resp:
        return json.load(resp)

run, label = os.environ["LESTUDS_RUN_ID"], os.environ["LESTUDS_SECTION"]
# LESTUDS_SECTION may be a name; resolve it to an id either way.
section = next(s["id"] for s in call("GET", "/api/v1/sections") if label in (s["id"], s["name"]))
if sys.argv[1] == "refresh":
    call("POST", "/api/v1/suggestions", {"run_id": run, "section_id": section, "items": [{
        "url": "https://example.com/async-rust-in-production",
        "title": "Async Rust in Production",
        "medium": "article", "est_minutes": 18,
        "rationale": "Follows the async internals piece with real operational lessons.",
        "source": "parity-home"}]})
else:
    items = call("GET", "/api/v1/items?section=" + section)["items"]
    stale = next(i for i in items if i["title"].startswith("Outdated"))
    call("POST", "/api/v1/audits", {"run_id": run, "verdicts": [{
        "item_id": stale["id"], "grade": "superseded",
        "reason": "Covers a database version two majors behind current.",
        "proposed_action": "delete"}]})
PY
chmod +x "$DIR/hooks/freshness.py"

SERVE_PID=
start_serve() {
  "$BIN" serve >"$DIR/serve.log" 2>&1 &
  SERVE_PID=$!
  PIDS+=("$SERVE_PID")
  for _ in $(seq 1 50); do
    [ "$(health "$PORT")" = 200 ] && return 0
    kill -0 "$SERVE_PID" 2>/dev/null || { cat "$DIR/serve.log" >&2; die "serve exited"; }
    sleep 0.2
  done
  die "serve did not become healthy on $PORT"
}
stop_serve() { kill "$SERVE_PID" 2>/dev/null || true; wait "$SERVE_PID" 2>/dev/null || true; }

# First serve only to read the Systems section id; commands are keyed by id and
# config is read at startup, so serve is restarted after config.json is updated.
start_serve
SECTION_ID=$(curl -s --noproxy '*' -H "Authorization: Bearer $(cat "$DIR/token")" "http://127.0.0.1:$PORT/api/v1/sections" |
  python3 -c 'import json,sys
print(next(s["id"] for s in json.load(sys.stdin) if s["name"]=="Systems"))')
stop_serve

# Absolute interpreter: the hook runs without a shell, and version-manager shims need PATH.
PY3=$(python3 -c 'import sys; print(sys.executable)')
python3 - "$DIR/config.json" "$SECTION_ID" "$DIR/hooks/freshness.py" "$PY3" <<'PY'
import json, sys
path, sid, hook, py = sys.argv[1:]
cfg = json.load(open(path))
cfg["section_commands"] = {sid: {"refresh": [py, hook, "refresh"], "audit": [py, hook, "audit"]}}
json.dump(cfg, open(path, "w"), indent=2)
PY

start_serve
lestuds suggest Systems
lestuds audit Systems
stop_serve

echo "seeded $DIR (api port $PORT, fixtures served on $FIX_PORT and stopped)"
lestuds list --limit 50
