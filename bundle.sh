#!/bin/zsh
# Builds "cl-audio.app": macOS asks for microphone and system-audio permission only for bundled apps
# with the usage descriptions below, and LSUIElement keeps it out of the Dock.
set -euo pipefail
cd "${0:A:h}"

cargo build --release
app="target/cl-audio.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/cl-audio "$app/Contents/MacOS/cl-audio"
cp assets/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>tech.dieffe.cl-audio</string>
  <key>CFBundleName</key><string>cl-audio</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleExecutable</key><string>cl-audio</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSMinimumSystemVersion</key><string>14.4</string>
  <key>LSUIElement</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Registra la tua voce durante le riunioni Teams.</string>
  <key>NSAudioCaptureUsageDescription</key><string>Registra l'audio dei partecipanti alle riunioni Teams.</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
echo "Creato: $app"

# Install where it survives this build folder, and start it at every login.
installed="$HOME/Applications/cl-audio.app"
mkdir -p "$HOME/Applications" "$HOME/Library/LaunchAgents"

# Quitting the app while it records or processes would lose the meeting: the app lists those folders here.
busy="$HOME/Library/Application Support/cl-audio/busy"
was_running=false
if pgrep -xq cl-audio; then
  was_running=true
  if [[ -s "$busy" ]]; then
    echo "cl-audio sta registrando o elaborando, installazione annullata:" >&2
    sed 's/^/  /' "$busy" >&2
    echo "Riprova quando ha finito (la build è pronta in $app)." >&2
    exit 1
  fi
  osascript -e 'quit app "cl-audio"' 2>/dev/null || true
  while pgrep -xq cl-audio; do sleep 0.5; done
fi
rm -rf "$installed"
ditto "$app" "$installed"
cat > "$HOME/Library/LaunchAgents/tech.dieffe.cl-audio.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>tech.dieffe.cl-audio</string>
  <key>ProgramArguments</key>
  <array><string>/usr/bin/open</string><string>-a</string><string>$installed</string></array>
  <key>RunAtLoad</key><true/>
  <key>AssociatedBundleIdentifiers</key><string>tech.dieffe.cl-audio</string>
</dict>
</plist>
PLIST
echo "Installata: $installed (si avvia al login)"
if $was_running; then
  open "$installed"
  echo "Riavviata."
fi
