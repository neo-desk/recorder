mkdir -p shots; S=$PWD/shots; U=/tmp/ui; R=$RUNNER_TEMP/recs; mkdir -p "$R"
export NEO_CONFIG_DIR=$RUNNER_TEMP/conf; mkdir -p $NEO_CONFIG_DIR/apps; printf 'launch-at-startup = false\n' > $NEO_CONFIG_DIR/apps/neo-recorder.toml
sw_vers -productVersion; $U screens; which ffmpeg || { brew install ffmpeg >/dev/null 2>&1; which ffmpeg; }
ffmpeg -y -loglevel error -f lavfi -i testsrc2=s=1280x720:d=6 -pix_fmt yuv420p "$R/Neo Recording 2026-12-24 at 19.17.00.mp4" </dev/null
ffmpeg -y -loglevel error -f lavfi -i smptebars=s=1280x720:d=5 -pix_fmt yuv420p "$R/Neo Recording 2026-12-23 at 08.05.00.mp4" </dev/null
open -a TextEdit; sleep 3; osascript -e 'tell application "TextEdit" to make new document' ; osascript -e 'tell application "TextEdit" to activate'; sleep 1
target/release/neo-recorder --dir "$R" --hidden --include-bar 2>shots/err.txt & A=$!
say() { echo "$1: $($U say $A) recordings=$(ls "$R" | wc -l | tr -d ' ')"; }
shot() { screencapture -x $S/$1.png; say $1; }
text() { echo "   TextEdit holds: $(osascript -e 'with timeout of 8 seconds' -e 'tell application "TextEdit" to get text of document 1' -e 'end timeout' 2>&1 | head -c 80)"; }
$U move 700 400; sleep 5; shot 00-before; $U type; sleep .4; text
for n in 1 2 3; do ( sleep .15; $U open ) & echo "out $n: $($U slide 1200 300)"; sleep .6; ( sleep .15; $U esc ) & echo "back $n: $($U slide 900 300)"; sleep .5; say "after escape $n"; done
$U type; sleep .4; text
$U open; sleep 1.5; shot 11-open; $U esc; sleep 1
$U open; sleep 1.5; $U click 200 310; sleep 3; shot 30-player; $U esc; sleep 1; shot 31-player-closed
$U click 900 600; sleep 1; say 33-clicked-beside; $U type; sleep .3; text
$U open; sleep 1.5; $U click 342 38; sleep 1; shot 32-settings; $U esc; sleep .6; $U esc; sleep .6; say 'escape twice'
$U open; sleep 1.5; $U click 140 98; sleep 5; shot 50-recording; $U open; sleep 5; shot 51-stopped; ls "$R"
$U open; sleep 1
osascript -e 'tell application "TextEdit" to activate'; sleep 1; $U full; sleep 3; shot 60-full-screen-app; $U open; sleep 1.5; shot 61-over-it; $U esc; sleep 1; shot 62-back; $U full; sleep 2
a=$(ps -o cputime= -p $A); sleep 5; echo "cpu time hidden: $a -> $(ps -o cputime= -p $A)"
kill $A; sleep 1
printf 'launch-at-startup = false\nbackground-recording-minutes = 1\n' > $NEO_CONFIG_DIR/apps/neo-recorder.toml
target/release/neo-recorder --dir "$R" --hidden --include-bar 2>shots/err2.txt & A=$!
sleep 16; ls -la $TMPDIR/neo-cap-replay-*/ | tail -4; $U save; sleep 4; ls -la "$R"; for f in "$R"/Neo\ Replay*; do ffprobe -v error -show_entries stream=codec_name,width,height:format=duration -of compact "$f"; done
kill $A; sleep 2; $U move 700 400
target/release/neo-recorder --dir "$R" --include-bar 2>>shots/err2.txt & A=$!
sleep 4; shot 70-opened-as-it-starts; say 'started without --hidden'; $U esc; sleep 1; shot 71-shut
kill $A; sleep 1; cat shots/err.txt shots/err2.txt; exit 0
