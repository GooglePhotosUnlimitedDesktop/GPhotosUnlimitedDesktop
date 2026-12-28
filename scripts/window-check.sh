#!/bin/sh
# Opens the demo window for some seconds, takes a picture and fails if the
# program ended by itself. Used by CI on Linux and macOS.
set -e
cd "$(dirname "$0")/.."
if [ "$(uname)" = Linux ] && [ -z "$DISPLAY" ]; then
    exec xvfb-run -a -s "-screen 0 1400x900x24" "$0"
fi
cargo build --locked -p desktop-ui --example demo
demo=$(find target/debug -type f -name demo -perm -u+x | head -n 1)
"$demo" library en light >target/window.log 2>&1 &
program=$!
sleep 15
if [ "$(uname)" = Linux ]; then
    import -window root target/window.png
else
    screencapture -x target/window.png || true
fi
if ! kill "$program" 2>/dev/null; then
    cat target/window.log
    echo "The window closed by itself."
    exit 1
fi
cat target/window.log
