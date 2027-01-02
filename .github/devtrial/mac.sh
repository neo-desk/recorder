# The microphone chosen in NeoCap on a Mac: BlackHole 2ch plays a tone back
# into its own input; BlackHole 16ch, the default input, hears nothing.
O=$PWD/shots; R=/tmp/recs; mkdir -p $O $R
export NEO_CONFIG_DIR=/tmp/conf; mkdir -p $NEO_CONFIG_DIR/apps
say() { echo "--- $*"; }
sw_vers -productVersion
SwitchAudioSource -a -t input; SwitchAudioSource -a -t output
SwitchAudioSource -t output -s "BlackHole 2ch"; SwitchAudioSource -t input -s "BlackHole 16ch"
echo "default input: $(SwitchAudioSource -c -t input), output: $(SwitchAudioSource -c -t output)"
bundle() { # program name id plist-extra
  mkdir -p /tmp/$2.app/Contents/MacOS; cp $1 /tmp/$2.app/Contents/MacOS/; cat > /tmp/$2.app/Contents/Info.plist <<P
<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>$3</string><key>CFBundleExecutable</key><string>$(basename $1)</string><key>CFBundleName</key><string>$2</string><key>CFBundlePackageType</key><string>APPL</string><key>NSHighResolutionCapable</key><true/>$4</dict></plist>
P
  codesign --force --deep --sign - --identifier $3 -r "=designated => identifier \"$3\"" /tmp/$2.app; }
bundle target/release/neo-recorder NeoCap org.neo.Recorder '<key>LSUIElement</key><true/><key>NSMicrophoneUsageDescription</key><string>NeoCap records sound from the microphone when you turn that option on.</string>'
N=/tmp/NeoCap.app/Contents/MacOS/neo-recorder

say devices; $N --list-devices | tee $O/devices.txt
ID2=$(awk -F'\t' '$1=="input" && $3=="BlackHole 2ch"{print $2}' $O/devices.txt)
ID16=$(awk -F'\t' '$1=="input" && $3=="BlackHole 16ch"{print $2}' $O/devices.txt)
echo "2ch=$ID2 16ch=$ID16"

ffmpeg -hide_banner -loglevel error -f lavfi -i "sine=frequency=440:duration=120" -y /tmp/tone.wav
afplay /tmp/tone.wav & P=$!

rec() { # name, settings line, expect
  say "$1 ($3)"
  printf 'launch-at-startup = false\n%s\n' "$2" > $NEO_CONFIG_DIR/apps/neo-recorder.toml
  rm -f $R/*; $N --dir $R --record --mic --for 4 2>>$O/err.txt & A=$!
  for i in $(seq 60); do f=$(ls -t $R/Neo* 2>/dev/null | head -1); [ -s "$f" ] && ! ls -A $R | grep -q '^\.' && break; sleep .5; done
  sleep 1; kill $A 2>/dev/null; wait $A 2>/dev/null
  if [ -n "$f" ]; then mv "$f" "$O/$1.mov"; ffprobe -v error -show_entries stream=codec_type,channels,duration -of compact "$O/$1.mov"
    ffmpeg -hide_banner -i "$O/$1.mov" -map 0:a:0 -af astats=metadata=0 -f null - 2>&1 | grep -E "RMS level dB|Peak level dB" | tail -2
  else echo "NO RECORDING $1"; fi
}
rec chosen-2ch "audio-input = \"$ID2\"" "the tone, loud"
rec chosen-16ch "audio-input = \"$ID16\"" "silence"
rec default "" "silence: the default input is 16ch, by screencapture"
rec gone 'audio-input = "not-there"' "silence: falls back to the default"
kill $P 2>/dev/null

say pictures; $N --snapshot $O/snap 2>&1 | grep wrote
cat $O/err.txt 2>/dev/null | tail -20; exit 0
