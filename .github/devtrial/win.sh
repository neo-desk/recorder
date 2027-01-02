# The devices chosen in NeoCap on Windows: listed, recorded from, and the
# default taken where the one chosen is gone. A tone plays on the default output.
O=$PWD/shots; R=$(cygpath -u "$RUNNER_TEMP")/recs; mkdir -p $O $R
C=$(cygpath -u "$RUNNER_TEMP")/conf; mkdir -p $C/apps; export NEO_CONFIG_DIR=$(cygpath -w $C)
say() { echo "--- $*"; }
powershell -Command "Start-Service Audiosrv -ErrorAction SilentlyContinue; Get-Service Audiosrv | Format-Table -AutoSize; Get-CimInstance Win32_SoundDevice | Format-Table Name,Status -AutoSize"
N=target/release/neo-recorder.exe

say devices; $N --list-devices | tee $O/devices.txt
OUT=$(awk -F'\t' '$1=="output"{print $2; exit}' $O/devices.txt)
IN=$(awk -F'\t' '$1=="input"{print $2; exit}' $O/devices.txt)
echo "output=[$OUT] input=[$IN]"

ffmpeg -hide_banner -loglevel error -f lavfi -i "sine=frequency=440:duration=120" -y "$RUNNER_TEMP/tone.wav"
powershell -Command "\$p = New-Object Media.SoundPlayer '$RUNNER_TEMP\\tone.wav'; \$p.PlayLooping(); Start-Sleep 200" & P=$!
sleep 2

rec() { # name, settings line, flag, expect
  say "$1 ($4)"
  printf 'launch-at-startup = false\n%s\n' "$2" > $C/apps/neo-recorder.toml
  rm -f $R/*; $N --dir "$(cygpath -w $R)" --record $3 --for 4 2>>$O/err.txt & A=$!
  for i in $(seq 60); do f=$(ls -t $R/Neo* 2>/dev/null | head -1); [ -s "$f" ] && ! ls -A $R | grep -q '^\.' && break; sleep .5; done
  sleep 2; kill $A 2>/dev/null; taskkill //F //IM neo-recorder.exe >/dev/null 2>&1
  if [ -n "$f" ]; then mv "$f" "$O/$1.mp4"; ffprobe -v error -show_entries stream=codec_type,channels,duration -of compact "$O/$1.mp4"
    ffmpeg -hide_banner -i "$O/$1.mp4" -map 0:a:0 -af astats=metadata=0 -f null - 2>&1 | grep -E "RMS level dB|Peak level dB" | tail -2
  else echo "NO RECORDING $1"; fi
}
[ -n "$OUT" ] && rec output-chosen "audio-output = \"$OUT\"" --sound "the tone, from the output chosen by name"
OUT2=$(awk -F'\t' '$1=="output"{n++; if (n==2) {print $2; exit}}' $O/devices.txt)
[ -n "$OUT2" ] && rec output-other "audio-output = \"$OUT2\"" --sound "silence: nothing plays on the other output"
rec output-gone 'audio-output = "Not there"' --sound "the tone: falls back to the default output"
[ -n "$IN" ] && rec mic-chosen "audio-input = \"$IN\"" --mic "a track from the input chosen by name"
kill $P 2>/dev/null; powershell -Command "Get-Process powershell | Where-Object { \$_.Id -ne \$PID } | Stop-Process -Force" 2>/dev/null; sleep 1
[ -n "$OUT2" ] && rec other-quiet "audio-output = \"$OUT2\"" --sound "silence: nothing plays at all"
rec default-quiet "" --sound "silence: nothing plays at all"

say pictures; $N --snapshot "$(cygpath -w $O/snap)" 2>&1 | grep wrote
grep TRIAL $O/err.txt; tail -20 $O/err.txt 2>/dev/null; exit 0
