O=$PWD/shots; mkdir -p $O; U=/tmp/ui; R=/tmp/recs; mkdir -p $R
export NEO_CONFIG_DIR=/tmp/conf; mkdir -p $NEO_CONFIG_DIR/apps
printf 'launch-at-startup = false\nbackground-recording-minutes = 1\n' > $NEO_CONFIG_DIR/apps/neo-recorder.toml
sw_vers -productVersion; csrutil status; $U screens
SwitchAudioSource -a; SwitchAudioSource -c; echo "input: $(SwitchAudioSource -c -t input)"
bundle() { # program name id
  mkdir -p /tmp/$2.app/Contents/MacOS; cp $1 /tmp/$2.app/Contents/MacOS/; cat > /tmp/$2.app/Contents/Info.plist <<P
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>$3</string><key>CFBundleExecutable</key><string>$(basename $1)</string><key>CFBundleName</key><string>$2</string><key>CFBundlePackageType</key><string>APPL</string><key>NSHighResolutionCapable</key><true/>$4</dict></plist>
P
  codesign --force --deep --sign - --identifier $3 -r "=designated => identifier \"$3\"" /tmp/$2.app; }
bundle target/release/neo-recorder NeoCap org.neo.Recorder '<key>LSUIElement</key><true/><key>NSMicrophoneUsageDescription</key><string>NeoCap records sound from the microphone when you turn that option on.</string>'
bundle /tmp/beeper Beeper org.neo.beeper
N=/tmp/NeoCap.app/Contents/MacOS/neo-recorder; NEO=$PWD/target/release/neo
say() { echo "--- $*"; }
told() { $NEO run "$@" || echo "neo run $*: $?"; }
saved() { # name: waits for the recording and gives it a name
  for i in $(seq 40); do f=$(ls -t $R/Neo* 2>/dev/null | head -1); [ -n "$f" ] && ! ls -A $R | grep -q '^\.Neo' && break; sleep .25; done
  if [ -n "$f" ]; then sleep .3; mv "$f" "$O/$1.mov"; ffprobe -v error -show_entries stream=codec_name,width,height,duration,avg_frame_rate,channels:format=duration,size -of compact "$O/$1.mov"
    ffmpeg -hide_banner -i "$O/$1.mov" -map 0:a:0 -af astats=metadata=0 -f null - 2>&1 | grep -E "Overall|RMS level|Peak level" | tail -3
  else echo "NO RECORDING $1"; fi; }
rec() { # name seconds
  told recorder.record; sleep $2; told recorder.stop; saved $1; }

say pictures of the switches
$N --dir $R 2>$O/err.txt & A=$!
sleep 6; screencapture -x $O/pane.png; $U esc; sleep 1
say 'nothing playing, nothing moving'; told recorder.computer-sound true; rec quiet 4
open /tmp/Beeper.app; sleep 3
say computer sound; rec computer 5; screencapture -x $O/while.png
say pause and resume; told recorder.record; sleep 2; told recorder.pause; sleep 1.5; told recorder.resume; sleep 2; told recorder.stop; saved paused
say both; told recorder.microphone true; rec both 4
say microphone alone; told recorder.computer-sound false; rec microphone 4
say neither; told recorder.microphone false; rec neither 3
say 'the background recording'; told recorder.save-replay; sleep 4; saved replay
pkill Beeper; sleep 1
say 'afplay, which has no window'; ffmpeg -loglevel error -y -f lavfi -i sine=440:d=8 -af volume=4 /tmp/tone.wav; afplay /tmp/tone.wav & told recorder.computer-sound true; rec afplay 3; wait %2 2>/dev/null
say 'a window alone, with another app playing'; open /tmp/Beeper.app; sleep 2; id=$($N --list-windows | awk -F'\t' '/Beeper/{print $1;exit}'); echo "window $id"
told recorder.mode window; told recorder.refresh; told recorder.choose-window $id; afplay /tmp/tone.wav & rec window 3
told recorder.quit; sleep 2; pgrep -l neo-recorder; ls -A $R
say an area, from the command line; $N --dir $R --mode area --sound --record --for 3 2>>$O/err.txt & sleep 7; saved area; pkill neo-recorder; sleep 1
say with the bar; $N --dir $R --sound --record --for 3 --include-bar 2>>$O/err.txt & sleep 7; saved bar; pkill neo-recorder; sleep 1
say the older window; echo 'look = "window"' >> $NEO_CONFIG_DIR/apps/neo-recorder.toml; $N --dir $R 2>>$O/err.txt & sleep 4; screencapture -x $O/window-look.png; pkill neo-recorder; sleep 1
sed -i '' 's/^look.*//' $NEO_CONFIG_DIR/apps/neo-recorder.toml
say 'the permission, as an app of its own'
tccutil reset ScreenCapture org.neo.Recorder; tccutil reset Microphone org.neo.Recorder
launchctl setenv NEO_CONFIG_DIR $NEO_CONFIG_DIR
open -n /tmp/NeoCap.app --args --dir $R; sleep 4; screencapture -x $O/perm-1.png; told recorder.computer-sound true; told recorder.record; sleep 4; screencapture -x $O/perm-2.png; told recorder.stop; sleep 2; ls -A $R; pkill neo-recorder; sleep 1
kill $A 2>/dev/null; cat $O/err.txt; ls -la $O; exit 0
