#!/usr/bin/env bash
set -euo pipefail
repo_root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd -- "$repo_root"
cargo build --locked --example ui_preview --example desktop_smoke --example focus_smoke --example focus_actual
build_root=${CARGO_TARGET_DIR:-$repo_root/target}
python3 scripts/disposable.py MYWHISPER_AUDIT_ROOT focus16 env MYWHISPER_DB_KEY=0000000000000000000000000000000000000000000000000000000000000000 GDK_BACKEND=x11 GTK_A11Y=none G_DEBUG=fatal-criticals GSK_RENDERER=cairo dbus-run-session -- xvfb-run -a timeout 90 "$build_root/debug/examples/focus_smoke"
python3 scripts/disposable.py MYWHISPER_AUDIT_ROOT focusactual env MYWHISPER_DB_KEY=0000000000000000000000000000000000000000000000000000000000000000 GDK_BACKEND=x11 GTK_A11Y=none G_DEBUG=fatal-criticals GSK_RENDERER=cairo dbus-run-session -- xvfb-run -a timeout 150 "$build_root/debug/examples/focus_actual"
# 1280 wide has the usage column, 420 stacks everything.
for size in 1280x800 420x700; do
  python3 scripts/disposable.py MYWHISPER_AUDIT_ROOT historyui env MYWHISPER_DB_KEY=0000000000000000000000000000000000000000000000000000000000000000 GDK_BACKEND=x11 GTK_A11Y=none G_DEBUG=fatal-criticals GSK_RENDERER=cairo dbus-run-session -- xvfb-run -a -s "-screen 0 1600x1200x24" timeout 40 "$build_root/debug/examples/ui_preview" home light en --history 400 --expanded --size "$size" --history-smoke
done
for configuration in 'light en' 'dark es'; do
  read -r theme language <<< "$configuration"
  python3 scripts/disposable.py MYWHISPER_AUDIT_ROOT nativeui env MYWHISPER_DB_KEY=0000000000000000000000000000000000000000000000000000000000000000 GDK_BACKEND=x11 GTK_A11Y=none G_DEBUG=fatal-criticals GSK_RENDERER=cairo dbus-run-session -- xvfb-run -a -s "-screen 0 1920x1080x24" timeout 60 "$build_root/debug/examples/ui_preview" home "$theme" "$language" --smoke
  python3 scripts/disposable.py MYWHISPER_AUDIT_ROOT desktopui env GDK_BACKEND=x11 GTK_A11Y=none G_DEBUG=fatal-criticals GSK_RENDERER=cairo dbus-run-session -- xvfb-run -a timeout 15 "$build_root/debug/examples/desktop_smoke" "$theme"
done
