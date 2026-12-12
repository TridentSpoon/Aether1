#!/usr/bin/env bash
# ==============================================================================
# Project AETHER1 AI - 1-Click Launch Script
# Starts the native Rust server (headless --serve mode) and opens the HUD in a browser.
# This is a dev convenience only -- the real way to run AETHER1 is the native desktop app
# (see scripts/install_desktop_app.sh); this just gives the same backend a browser tab.
# ==============================================================================

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

# The HUD is opened through backend/serve_local_open.html rather than at its address: the
# server asks for this computer's key now, and that page is what hands the key to a browser
# (in the address's fragment, which no server sees). Opening the page instead of an address
# with the key in it keeps the key out of the process list, where anyone on the machine can
# read a command line. The server writes the page as it starts, so it is waited for briefly;
# without it the plain address is opened, and the HUD says how to get the key.
OPEN_PAGE="$SCRIPT_DIR/backend/serve_local_open.html"
hud_target() {
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        [ -f "$OPEN_PAGE" ] && break
        sleep 0.5
    done
    if [ -f "$OPEN_PAGE" ]; then echo "$OPEN_PAGE"; else echo "http://localhost:8378"; fi
}
hud_url() {
    case "$1" in
        http*) echo "$1" ;;
        *) echo "file://$1" ;;
    esac
}

BIN="src-tauri/target/release/aether1"
if [ ! -x "$BIN" ]; then
    echo "⚡ No release build found. Building (first build can take a few minutes)..."
    (cd src-tauri && cargo build --release)
fi

echo "======================================================================"
echo "🌐 LAUNCHING AETHER1 AI CORE"
echo "======================================================================"

echo "🚀 Starting AETHER1 server on http://localhost:8378..."
"$BIN" --serve &
SERVER_PID=$!

# Wait briefly for the server to bind before opening a browser tab at it.
sleep 1

echo "💻 Opening Holographic Cyberpunk HUD in Browser..."
TARGET="$(hud_target)"
if command -v xdg-open &> /dev/null; then
    xdg-open "$TARGET" &
elif command -v python3 &> /dev/null; then
    python3 -m webbrowser "$(hud_url "$TARGET")" &
fi

echo ""
echo "✔ AETHER1 AI is running!"
echo "  - Web HUD: http://localhost:8378"
echo "  - Another tab: open backend/serve_local_open.html, which carries this computer's key"
echo "  - Press Ctrl+C to terminate"
echo "======================================================================"

cleanup() {
    echo ""
    echo "🛑 Shutting down AETHER1 server..."
    kill "$SERVER_PID" 2>/dev/null || true
    exit 0
}

trap cleanup SIGINT SIGTERM

wait $SERVER_PID
