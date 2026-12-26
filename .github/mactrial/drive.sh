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
$NEO watch recorder > $O/events.txt 2>&1 & W=$!
$N --dir $R 2>$O/err.txt & A=$!
sleep 5; $U esc; kill $W; $NEO watch recorder > $O/events.txt 2>&1 & W=$!
open /tmp/Beeper.app; sleep 9
say 'the background recording'; told recorder.save-replay; sleep 2; saved replay; ls -la /tmp $TMPDIR | grep replay
say computer sound; told recorder.computer-sound true; rec computer 5
say 'both, the microphone hearing the same tone'; told recorder.microphone true; rec both 5
say microphone alone; told recorder.computer-sound false; rec microphone 4
told recorder.microphone false; told recorder.computer-sound true
say paused twice; told recorder.record; sleep 2.5; told recorder.pause; sleep 1; told recorder.resume; sleep 2; told recorder.pause; sleep 1; told recorder.resume; sleep 2.5; told recorder.stop; saved paused
say 'paused at once, before there is a picture'; told recorder.record; sleep .45; told recorder.pause; sleep 1; told recorder.resume; sleep 2; told recorder.stop; saved at-once
say 'a window closed while it is recorded'; id=$($N --list-windows | awk -F'\t' '/Beeper/{print $1;exit}'); told recorder.mode window; told recorder.refresh; told recorder.choose-window $id; told recorder.record; sleep 3; pkill Beeper; sleep 4; saved closed; tail -2 $O/events.txt
told recorder.mode screen
say 'quit while it is being saved'; told recorder.record; sleep 3; told recorder.stop; told recorder.quit; sleep 1; pgrep -l neo-recorder; saved quit; ls -A $R
say pictures; $N --dir $O --include-bar 2>>$O/err.txt & sleep 5; screencapture -x $O/pane.png; pkill neo-recorder; sleep 1

say 'as an app of its own, asking'
L=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister; $L -f /tmp/NeoCap.app
launchctl setenv NEO_CONFIG_DIR $NEO_CONFIG_DIR
grant() { # service database
  echo 'identifier "org.neo.Recorder"' | csreq -r- -b /tmp/req.bin; h=$(xxd -p /tmp/req.bin | tr -d '\n')
  sudo sqlite3 "$2" "INSERT OR REPLACE INTO access(service,client,client_type,auth_value,auth_reason,auth_version,csreq,indirect_object_identifier,flags) VALUES('$1','org.neo.Recorder',0,2,4,1,X'$h','UNUSED',0)" && echo granted $1; }
S="/Library/Application Support/com.apple.TCC/TCC.db"; M="$HOME/Library/Application Support/com.apple.TCC/TCC.db"
open -n /tmp/NeoCap.app --args --dir $R; sleep 3; told recorder.computer-sound true; told recorder.record; sleep 4; screencapture -x $O/perm-refused.png; tail -1 $O/events.txt; told recorder.quit; sleep 1; pkill neo-recorder
osascript -e 'tell application "System Events" to click button "Deny" of window 1 of process "UserNotificationCenter"' 2>&1 | head -1
grant kTCCServiceScreenCapture "$S"; sudo killall tccd; killall tccd; sleep 1
open /tmp/Beeper.app; sleep 1
say 'allowed the screen, and the microphone asked for'
open -n /tmp/NeoCap.app --args --dir $R; sleep 4; screencapture -x $O/granted-0.png; told recorder.computer-sound true; told recorder.microphone true; told recorder.record; sleep 5; screencapture -x $O/granted-1.png; told recorder.stop; saved granted; tail -1 $O/events.txt; screencapture -x $O/granted-2.png; told recorder.quit; sleep 1; pkill neo-recorder
say 'another build, signed the same way, as after an update'
strip /tmp/NeoCap.app/Contents/MacOS/neo-recorder 2>/dev/null; codesign --force --deep --sign - --identifier org.neo.Recorder -r '=designated => identifier "org.neo.Recorder"' /tmp/NeoCap.app; codesign -dv /tmp/NeoCap.app 2>&1 | grep CDHash
grant kTCCServiceMicrophone "$M"; killall tccd
open -n /tmp/NeoCap.app --args --dir $R; sleep 4; told recorder.computer-sound true; told recorder.microphone true; told recorder.record; sleep 4; screencapture -x $O/updated.png; told recorder.stop; saved updated; told recorder.quit; sleep 1
kill $W; cat $O/events.txt $O/err.txt; ls $O; exit 0
