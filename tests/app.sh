#!/usr/bin/env bash
# Starts the built app with a home folder of its own, so your settings stay as they are, and checks
# that it opens, finds the printer, shows a photo and saves its settings. Then it stops that one.
# Build the app first: bash build-mac.sh
set -uo pipefail
cd "$(dirname "$0")/.."
APP="target/aarch64-apple-darwin/release/bundle/macos/Printery.app"
OUT="$PWD/target/ui-tests"
HOME_FOLDER="$OUT/app-home"
SETTINGS="$HOME_FOLDER/Library/Application Support/com.printery.photoprint/prefs.json"
# It starts with settings from when it was called Lustre, and has to take them over.
BEFORE="$HOME_FOLDER/Library/Application Support/com.lustre.photoprint/prefs.json"
[[ -d "$APP" ]] || { echo "Build the app first: bash build-mac.sh"; exit 1; }
[[ -d "$OUT/photos" ]] || { echo "Run tests/ui/run.py first: it draws the photos."; exit 1; }

rm -rf "$HOME_FOLDER"
mkdir -p "$(dirname "$BEFORE")"
cat > "$BEFORE" <<JSON
{"v": 1, "doc": {"mode": "photos", "paper": "a4", "layout": "2up", "photos": [
  {"path": "$OUT/photos/1-wall.jpg", "fit": "fit", "adjust": {"brightness": 10, "fade": 40, "spots": [{"points": [[0.29, 0.61]], "radius": 0.02, "from": [0.1, 0.02]}]}},
  {"path": "/not/connected/IMG_1.jpg", "adjust": {"exposure": 0.7}}]}}
JSON
HOME="$HOME_FOLDER" "$APP/Contents/MacOS/printery" > "$OUT/app.log" 2>&1 &
PID=$!
for _ in $(seq 1 60); do sleep 0.25; grep -qs '"lighter"' "$SETTINGS" && break; done
sleep 1
python3 - "$SETTINGS" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))
wall, lost = p["doc"]["photos"]
checks = {
    "the settings are saved": "lighter" in p,
    "it found a printer": bool(p.get("printer")),
    "old settings are taken over": wall["adjust"]["exposure"] == 0.22 and wall["adjust"]["fade"] == 40,
    "a missing photo keeps its edits": lost["adjust"]["exposure"] == 0.7,
}
for name, ok in checks.items(): print("ok  " if ok else "FAIL", name)
sys.exit(not all(checks.values()))
PY
RESULT=$?
if kill -0 $PID 2>/dev/null; then echo "ok   it's still running"; else echo "FAIL it stopped by itself:"; tail -5 "$OUT/app.log"; RESULT=1; fi
WINDOW="$(swift - $PID <<'SWIFT'
import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
let windows = (CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]).filter { $0[kCGWindowOwnerPID as String] as? Int == pid }
let size = { (w: [String: Any]) -> Double in let b = w[kCGWindowBounds as String] as! [String: Double]; return b["Width"]! * b["Height"]! }
if let main = windows.max(by: { size($0) < size($1) }) { print(main[kCGWindowNumber as String]!) }
SWIFT
)"
[[ -n "$WINDOW" ]] && screencapture -x -o -l "$WINDOW" "$OUT/app.png" && echo "     picture: $OUT/app.png"
kill $PID 2>/dev/null
exit $RESULT
