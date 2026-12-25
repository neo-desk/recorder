mkdir -p shots; S=$PWD/shots; U=/tmp/ui; R=$RUNNER_TEMP/recs; mkdir -p "$R"
export NEO_CONFIG_DIR=$RUNNER_TEMP/conf; mkdir -p $NEO_CONFIG_DIR/apps; printf 'launch-at-startup = false\n' > $NEO_CONFIG_DIR/apps/neo-recorder.toml
sw_vers -productVersion; $U screens; which ffmpeg || { brew install ffmpeg >/dev/null 2>&1; which ffmpeg; }
ffmpeg -y -loglevel error -f lavfi -i testsrc2=s=1280x720:d=6 -pix_fmt yuv420p "$R/Neo Recording 2026-12-24 at 19.17.00.mp4" </dev/null
ffmpeg -y -loglevel error -f lavfi -i smptebars=s=1280x720:d=5 -pix_fmt yuv420p "$R/Neo Recording 2026-12-23 at 08.05.00.mp4" </dev/null
open -a TextEdit; sleep 3; $U new; open -a TextEdit; sleep 1
B=/tmp/NeoCap.app; mkdir -p $B/Contents/MacOS; cp target/release/neo-recorder $B/Contents/MacOS/
cat > $B/Contents/Info.plist <<P
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.neo.Recorder.trial</string><key>CFBundleExecutable</key><string>neo-recorder</string><key>CFBundleName</key><string>NeoCap</string><key>CFBundlePackageType</key><string>APPL</string><key>LSUIElement</key><true/><key>NSHighResolutionCapable</key><true/></dict></plist>
P
N=$B/Contents/MacOS/neo-recorder
say() { echo "$1: $($U say $A) recordings=$(ls "$R" | wc -l | tr -d ' ')"; }
shot() { screencapture -x $S/$1.png; say $1; }
$U move 700 400
$N --dir "$R" --include-bar 2>shots/err.txt & A=$!
sleep 5; shot 70-opened-as-it-starts; echo "cpu $(ps -o %cpu=,cputime= -p $A)"; sample $A 2 -file $S/sample.txt >/dev/null 2>&1; echo "cpu $(ps -o %cpu=,cputime= -p $A)"; $U esc; sleep 1; say 'and shut'
for n in 1 2 3; do ( sleep .15; $U open ) & echo "out $n: $($U slide 1200 300)"; sleep .5; ( sleep .15; $U esc ) & echo "back $n: $($U slide 900 300)"; sleep .5; say "after escape $n"; done
$U type; sleep .5; shot 10-typed-after
$U open; sleep 1.5; $U click 900 560; sleep 1; say 'clicked beside'
$U open; sleep 1.5; $U open; sleep 1; say 'shortcut again'
$U open; sleep 1.5; $U click 235 410; sleep 3; shot 30-player; $U esc; sleep 1; say 'escape: player'; $U esc; sleep 1; say 'escape: pane'
$U open; sleep 1.5; $U click 117 137; sleep 6; shot 50-recording; $U open; sleep 4; shot 51-stopped; ls "$R"
$U esc; sleep .5; $U esc; sleep .5; open -a TextEdit; sleep 1; $U full; sleep 3; shot 60-full-screen-app; $U open; sleep 2; shot 61-over-it; $U esc; sleep 1; shot 62-back
kill $A; sleep 1; cat shots/err.txt; exit 0
