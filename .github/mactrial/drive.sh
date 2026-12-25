mkdir -p shots; S=$PWD/shots; U=/tmp/ui; R=$RUNNER_TEMP/recs; mkdir -p "$R"
export NEO_CONFIG_DIR=$RUNNER_TEMP/conf; mkdir -p $NEO_CONFIG_DIR/apps; printf 'look = "pane"\nlaunch-at-startup = false\n' > $NEO_CONFIG_DIR/apps/neo-recorder.toml
sw_vers -productVersion; $U screens; which ffmpeg || { brew install ffmpeg >/dev/null 2>&1; which ffmpeg; }
ffmpeg -y -loglevel error -f lavfi -i testsrc2=s=1280x720:d=6 -pix_fmt yuv420p "$R/Neo Recording 2026-12-24 at 19.17.00.mp4" </dev/null
ffmpeg -y -loglevel error -f lavfi -i smptebars=s=1280x720:d=5 -pix_fmt yuv420p "$R/Neo Recording 2026-12-23 at 08.05.00.mp4" </dev/null
open -a TextEdit; sleep 3; osascript -e 'tell application "TextEdit" to make new document' ; osascript -e 'tell application "TextEdit" to activate'; sleep 1
target/release/neo-recorder --dir "$R" --hidden --include-bar 2>shots/err.txt & A=$!
say() { echo "$1: $($U say $A) recordings=$(ls "$R" | wc -l | tr -d ' ')"; }
shot() { screencapture -x $S/$1.png; say $1; }
$U move 700 400; sleep 5; shot 00-before
$U open; $U burst $S 10-out 1500; sleep 1; shot 11-open
$U esc; $U burst $S 20-back 1000; sleep 1; shot 21-gone; $U type; sleep .3; shot 22-typed
$U open; sleep 2; $U click 200 ${ROW:-480}; sleep 3; shot 30-player
$U esc; sleep 1; shot 31-player-closed
$U click 900 600; sleep 1.5; shot 33-clicked-beside
$U open; sleep 1; $U open; sleep 1; say 'shortcut twice'
$U open; sleep 1.5; $U click 140 145; sleep 5; shot 50-recording
$U open; sleep 5; shot 51-stopped; ls -la "$R"
a=$(ps -o cputime= -p $A); sleep 5; echo "cpu time hidden: $a -> $(ps -o cputime= -p $A)"
kill $A; sleep 1; cat shots/err.txt; exit 0
