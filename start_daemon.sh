#!/usr/bin/env bash
# ==============================================================================
# Project AETHER1 AI - Background Daemon Launcher
# Starts the native Rust server (headless --serve mode) silently in the background.
# This is a dev convenience only -- the real way to run AETHER1 is the native desktop app.
# ==============================================================================

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

mkdir -p "$SCRIPT_DIR/logs"
PID_FILE="$SCRIPT_DIR/logs/aether1.pid"
LOG_FILE="$SCRIPT_DIR/logs/aether1.log"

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
    (cd src-tauri && cargo build --release) >> "$LOG_FILE" 2>&1
fi

# Check if already running
if [ -f "$PID_FILE" ]; then
    OLD_PID=$(head -n 1 "$PID_FILE" 2>/dev/null || true)
    if [ -n "$OLD_PID" ] && ps -p "$OLD_PID" > /dev/null 2>&1; then
        echo "✔ AETHER1 is already running in background (PID: $OLD_PID)."
        if command -v xdg-open &> /dev/null; then
            xdg-open "$(hud_target)" > /dev/null 2>&1 &
        fi
        exit 0
    fi
fi

echo "🚀 Launching AETHER1 in background daemon mode..."

nohup "$BIN" --serve >> "$LOG_FILE" 2>&1 &
SERVER_PID=$!
echo "$SERVER_PID" > "$PID_FILE"

# Wait briefly for the server to bind
sleep 1

TARGET="$(hud_target)"
if command -v xdg-open &> /dev/null; then
    xdg-open "$TARGET" > /dev/null 2>&1 &
elif command -v python3 &> /dev/null; then
    python3 -m webbrowser "$(hud_url "$TARGET")" > /dev/null 2>&1 &
fi

echo "======================================================================"
echo "✨ AETHER1 IS RUNNING IN THE BACKGROUND!"
echo "  - Web HUD: http://localhost:8378"
echo "  - Another tab: open backend/serve_local_open.html, which carries this computer's key"
echo "  - Logs: $LOG_FILE"
echo "  - To stop at any time: ./stop.sh"
echo "======================================================================"

# Exit immediately so terminal does not need to stay open
exit 0
