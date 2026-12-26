mkdir -p shots; ffmpeg -version | head -1; cd /tmp
try() { # name, sound yes/no, more
  rm -rf p; mkdir p; echo "=== $1"; S=(); M=(-map 0:v); if [ $2 = yes ]; then python3 -I $GITHUB_WORKSPACE/.github/mactrial/feed.py 5555 12 & sleep .5; S=(-f f32le -ar 48000 -ac 2 -i tcp://127.0.0.1:5555); M=(-map 0:v -map 1:a -c:a aac -b:a 160k); fi; shift 2
  ffmpeg -y -loglevel verbose "$@" -f avfoundation -framerate 60 -capture_cursor 1 -i "Capture screen 0:none" "${S[@]}" -c:v h264_videotoolbox -b:v 20M -pix_fmt yuv420p -g 120 "${M[@]}" -f segment -segment_time 4 -segment_wrap 17 -segment_format mpegts -reset_timestamps 1 -flush_packets 1 p/piece-%04d.ts </dev/null >log 2>&1 & P=$!
  sleep 9; ls -la p | tail -n +4; tr '\r' '\n' < log | grep -v objc | tail -22 | cut -c1-220; kill -INT $P; sleep 1; kill -9 $P 2>/dev/null; pkill -f feed.py; sleep .5; }
try silent no
try sound yes
