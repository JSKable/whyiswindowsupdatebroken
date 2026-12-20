"""Draws icon.png and icon.ico: two update arrows with a break, on blue."""
import math, struct, zlib
def render(n):
    ss, out = 4, bytearray()
    def px(x, y):
        # rounded square
        r = .22; dx = max(abs(x-.5)-(.5-r), 0); dy = max(abs(y-.5)-(.5-r), 0)
        if math.hypot(dx, dy) > r: return (0, 0, 0, 0)
        u, v = x-.5, y-.5; d = math.hypot(u, v); a = math.degrees(math.atan2(v, u)) % 360
        white = abs(d-.27) < .052 and (25 < a < 150 or 205 < a < 330)
        for tip in (25, 205):
            t = math.radians(tip); cx, cy = .27*math.cos(t), .27*math.sin(t)
            fx, fy = math.sin(t), -math.cos(t); w = u-cx, v-cy
            f = w[0]*fx+w[1]*fy; s = abs(w[0]*math.cos(t)+w[1]*math.sin(t))
            if -.02 <= f <= .15 and s <= .125*(1-(f+.02)/.17): white = True
        if abs(u) < .038 and -.13 < v < .035: return (255, 200, 87, 255)
        if math.hypot(u, v-.1) < .045: return (255, 200, 87, 255)
        return (255, 255, 255, 255) if white else (15, 98, 171, 255)
    for j in range(n):
        for i in range(n):
            c = [px((i+(a+.5)/ss)/n, (j+(b+.5)/ss)/n) for a in range(ss) for b in range(ss)]
            al = sum(p[3] for p in c)
            out += bytes([sum(p[k]*p[3] for p in c)//al if al else 0 for k in range(3)] + [al//len(c)])
    return bytes(out)
def png(n):
    d = render(n); raw = b''.join(b'\0'+d[y*n*4:(y+1)*n*4] for y in range(n))
    ch = lambda t, b: struct.pack('>I', len(b))+t+b+struct.pack('>I', zlib.crc32(t+b))
    return b'\x89PNG\r\n\x1a\n'+ch(b'IHDR', struct.pack('>IIBBBBB', n, n, 8, 6, 0, 0, 0))+ch(b'IDAT', zlib.compress(raw, 9))+ch(b'IEND', b'')
sizes = [16, 24, 32, 48, 256]; imgs = [png(s) for s in sizes]
ico = struct.pack('<HHH', 0, 1, len(sizes)); off = 6+16*len(sizes)
for s, b in zip(sizes, imgs):
    ico += struct.pack('<BBBBHHII', s % 256, s % 256, 0, 0, 1, 32, len(b), off); off += len(b)
import os; here = os.path.dirname(os.path.abspath(__file__))
open(here+'/icon.ico', 'wb').write(ico+b''.join(imgs)); open(here+'/icon.png', 'wb').write(imgs[-1])
