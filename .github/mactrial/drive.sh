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
  for i in $(seq 40); do f=$(ls -t $R/Neo* 2>/dev/null | head -1); [ -s "$f" ] && ! ls -A $R | grep -q '^\.Neo\|txt$' && break; sleep .25; done
  if [ -n "$f" ]; then sleep .3; mv "$f" "$O/$1.mov"; ffprobe -v error -show_entries stream=codec_name,width,height,duration,avg_frame_rate,channels:format=duration,size -of compact "$O/$1.mov"
    ffmpeg -hide_banner -i "$O/$1.mov" -map 0:a:0 -af astats=metadata=0 -f null - 2>&1 | grep -E "Overall|RMS level|Peak level" | tail -3
  else echo "NO RECORDING $1"; fi; }
rec() { # name seconds
  told recorder.record; sleep $2; told recorder.stop; saved $1; }


SwitchAudioSource -t output -s "BlackHole 2ch"; SwitchAudioSource -t input -s "BlackHole 2ch"
F=$(which ffmpeg); mkdir -p /tmp/bin; printf '#!/bin/bash\necho "$(date +%%T) $$ $*" >> /tmp/ffmpeg.log\nexec %s "$@" 2>> /tmp/ffmpeg.log\n' $F > /tmp/bin/ffmpeg; chmod +x /tmp/bin/ffmpeg
PATH=/tmp/bin:$PATH $N --dir $R 2>$O/err.txt & A=$!
sleep 4; $U esc; open /tmp/Beeper.app; sleep 28
say 'the background recording'; told recorder.save-replay; sleep 3; saved replay; grep -v 'objc\|in#0' /tmp/ffmpeg.log | tail -5 | cut -c1-300
printf 'launch-at-startup = false\nbackground-recording-minutes = 1\nbackground-recording-microphone = true\n' > $NEO_CONFIG_DIR/apps/neo-recorder.toml; sleep 28; told recorder.save-replay; sleep 3; saved replay-both
$NEO watch recorder > $O/events.txt 2>&1 & W=$!
say computer sound; told recorder.computer-sound true; rec computer 5
say both; told recorder.microphone true; rec both 5; echo "beats from $(cat /tmp/beats.txt)"; grep ONSET $O/err.txt | tail -12; $U mic 2>/dev/null; /tmp/mic
rec both2 4; rec both3 4; grep ONSET $O/err.txt | tail -16
told recorder.computer-sound false; rec microphone 4; told recorder.computer-sound true
told recorder.microphone false
say paused twice; told recorder.record; sleep 2.5; told recorder.pause; sleep 1; told recorder.resume; sleep 2; told recorder.pause; sleep 1; told recorder.resume; sleep 2.5; told recorder.stop; saved paused
say 'a window closed while it is recorded'; id=$($N --list-windows | awk -F'\t' '/Beeper/{print $1;exit}'); told recorder.mode window; told recorder.refresh; told recorder.choose-window $id; told recorder.record; sleep 3; pkill Beeper; sleep 3; told recorder.stop; saved closed; tail -2 $O/events.txt
told recorder.quit; sleep 1; pgrep -l neo-recorder; printf 'launch-at-startup = false\n' > $NEO_CONFIG_DIR/apps/neo-recorder.toml

say pictures; PATH=/tmp/bin:$PATH $N --dir $R --include-bar 2>>$O/err.txt & sleep 5; screencapture -x $O/pane.png; pkill neo-recorder; sleep 1
echo 'look = "window"' >> $NEO_CONFIG_DIR/apps/neo-recorder.toml; PATH=/tmp/bin:$PATH $N --dir $R 2>>$O/err.txt & sleep 5; screencapture -x $O/window-look.png; pkill neo-recorder
cat $O/err.txt | grep -v ONSET; exit 0
