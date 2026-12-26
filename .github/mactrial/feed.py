import socket,time,struct,math,sys
# pcm over tcp as Feed sends it: zero is when ffmpeg connects, 0.4 s behind
s=socket.socket(); s.bind(('127.0.0.1',int(sys.argv[1]))); s.listen(1); c,_=s.accept(); t0=time.time(); n=0
try:
    while time.time()-t0<float(sys.argv[2]):
        time.sleep(.01); due=int((time.time()-t0-.4)*48000)
        if due>n: c.sendall(b''.join(struct.pack('<ff',v,v) for v in (0.3*math.sin(i*.13) for i in range(n,due)))); n=due
except OSError as e: print(e)
