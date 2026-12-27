"""Build the Material You (dark) PixelPlayer icon from the original silhouette.

Extracts soft coverage masks (blob / inner disc / music note) from orig_icon.png, cleans and
recomposes them on a dark plum squircle with a lavender-violet tonal palette.
Outputs: <out>/pixelplayer.png (512, RGBA) and <out>/pixelplayer.ico (multi-size).
"""
import math, os, sys
from PIL import Image, ImageChops, ImageFilter

TMP = os.path.dirname(os.path.abspath(__file__))
ORIG = os.path.join(TMP, "orig_icon.png")
ASSETS = sys.argv[1] if len(sys.argv) > 1 else TMP
N = 512
ART_SCALE = 1.14          # relative to the original canvas

def clamp(v, a=0.0, b=1.0):
    return a if v < a else (b if v > b else v)

def smooth(x):
    x = clamp(x)
    return x * x * (3 - 2 * x)

def hexc(h):
    h = h.lstrip("#")
    return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16))

def lerp(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))

# ── 1. soft masks from the original ─────────────────────────────────────────
orig = Image.open(ORIG).convert("RGB")
W, H = orig.size
op = orig.load()
BG = (240, 255, 234)

outer = Image.new("L", (W, H), 0)
disc = Image.new("L", (W, H), 0)
note = Image.new("L", (W, H), 0)
po, pd, pn = outer.load(), disc.load(), note.load()
for y in range(H):
    for x in range(W):
        r, g, b = op[x, y]
        d = math.sqrt((r - BG[0]) ** 2 + (g - BG[1]) ** 2 + (b - BG[2]) ** 2)
        co = smooth((d - 18.0) / 62.0)                    # silhouette vs background
        cn = clamp((174.0 - g) / 52.0) * co               # dark ink note
        cd = clamp((r - 116.0) / 56.0) * co               # pale disc (blob has low r, note low r)
        po[x, y] = int(255 * co)
        pn[x, y] = int(255 * cn)
        pd[x, y] = int(255 * cd)
# (no pre-blur here: smoothing happens after upscaling, where it removes pixel jitter cleanly)

def crisp(img, band=0.14):
    """smooth-step coverage around 0.5 -> clean anti-aliased edge without stair-step noise"""
    lut = [int(255 * smooth(((v / 255.0) - (0.5 - band)) / (2.0 * band))) for v in range(256)]
    return img.point(lut)

def place(mask, canvas=N):
    w = round(W * (canvas / W) * ART_SCALE)
    m = mask.resize((w, w), Image.BICUBIC).filter(ImageFilter.GaussianBlur(1.25))
    m = crisp(m)
    out = Image.new("L", (canvas, canvas), 0)
    off = (canvas - w) // 2
    out.paste(m, (off, off))
    return out

m_outer = place(outer)
m_note = place(note).filter(ImageFilter.MaxFilter(5))  # +2px so the note fully covers its soft outer edge
# blob paint mask: never paint lavender under the part of the note that sticks out over the tile
m_blob = ImageChops.multiply(m_outer, ImageChops.invert(m_note))
# disc: opening drops 1px slivers where the note meets the background, keeps the real disc
m_disc = place(disc).filter(ImageFilter.MinFilter(5)).filter(ImageFilter.MaxFilter(5))
m_disc = ImageChops.multiply(m_disc, m_blob)
ART_BOX = m_outer.getbbox()
print("art box:", ART_BOX, "canvas", N)

# ── 2. gradient helpers ──────────────────────────────────────────────────────
def lgrad(c0, c1, c2, angle=-35.0, stop=0.55, box=None):
    S = 256
    img = Image.new("RGB", (S, S))
    p = img.load()
    a = math.radians(angle)
    dx, dy = math.cos(a), math.sin(a)
    if box is None:
        cx = cy = 0.5 * N
        half = N * 0.5
    else:
        x0, y0, x1, y1 = box
        cx, cy = (x0 + x1) / 2.0, (y0 + y1) / 2.0
        half = 0.5 * max(x1 - x0, y1 - y0) * 1.04
    for y in range(S):
        for x in range(S):
            px = (x + 0.5) / S * N
            py = (y + 0.5) / S * N
            u = clamp(((px - cx) * dx + (py - cy) * dy) / (2.0 * half) + 0.5)
            if u < stop:
                c = lerp(c0, c1, u / stop)
            else:
                c = lerp(c1, c2, (u - stop) / (1 - stop))
            p[x, y] = tuple(int(v) for v in c)
    return img.resize((N, N), Image.BICUBIC)

def radial(c_in, c_out, cx, cy, radius, box=None):
    S = 256
    if box is not None:
        x0, y0, x1, y1 = box
        cx = x0 + (x1 - x0) * cx
        cy = y0 + (y1 - y0) * cy
        radius = radius * (x1 - x0)
    else:
        cx *= N; cy *= N; radius *= N
    img = Image.new("RGB", (S, S))
    p = img.load()
    for y in range(S):
        for x in range(S):
            px = (x + 0.5) / S * N
            py = (y + 0.5) / S * N
            t = smooth(math.hypot(px - cx, py - cy) / radius)
            p[x, y] = tuple(int(v) for v in lerp(c_in, c_out, t))
    return img.resize((N, N), Image.BICUBIC)

# ── 3. squircle tile (superellipse, Material-style rounded square) ───────────
SQ = Image.new("L", (N, N), 0)
p = SQ.load()
half = N / 2 - 2.0
n = 4.4
aa = 1.3
for y in range(N):
    for x in range(N):
        u = abs((x + 0.5 - N / 2) / half)
        v = abs((y + 0.5 - N / 2) / half)
        f = (u ** n + v ** n) ** (1.0 / n)
        p[x, y] = int(255 * smooth((1.0 - f) * half / aa + 0.5))

# background: deep plum-charcoal, violet glow behind the artwork
tile = Image.new("RGB", (N, N))
pt = tile.load()
for y in range(N):
    for x in range(N):
        pt[x, y] = tuple(int(v) for v in lerp(hexc("#241D36"), hexc("#0D0B13"), y / (N - 1)))
glow = radial(hexc("#3E2F6C"), hexc("#0D0B13"), 0.5, 0.47, 0.62)
tile = Image.blend(tile, glow, 0.58)

canvas = Image.new("RGBA", (N, N), (0, 0, 0, 0))
canvas.paste(tile, (0, 0), SQ)

# faint inner rim light on the squircle edge
edge = Image.new("RGBA", (N, N), (255, 255, 255, 0))
rim = ImageChops.difference(SQ, SQ.filter(ImageFilter.MinFilter(5))).point(lambda v: int(v * 0.15))
edge.putalpha(rim)
canvas = Image.alpha_composite(canvas, edge)

# ── 4. artwork ───────────────────────────────────────────────────────────────
# drop shadow under the blob
sh = m_outer.filter(ImageFilter.GaussianBlur(20)).point(lambda v: int(v * 0.55))
shadow = Image.new("RGBA", (N, N), (5, 3, 10, 0))
shadow.putalpha(ImageChops.multiply(sh, SQ))
shadow = ImageChops.offset(shadow, 0, 11)
canvas = Image.alpha_composite(canvas, shadow)

# blob: bright lavender top-left -> violet bottom-right, soft top-left sheen
blob = lgrad(hexc("#EFE6FF"), hexc("#B79EFF"), hexc("#7350E0"), angle=50.0, stop=0.52, box=ART_BOX)
sheen = radial((255, 255, 255), (255, 255, 255), 0.22, 0.18, 0.58, box=ART_BOX).point(lambda v: int(v * 0.24))
blob = ImageChops.screen(blob, sheen)
blob_rgba = blob.convert("RGBA"); blob_rgba.putalpha(m_blob)
canvas = Image.alpha_composite(canvas, blob_rgba)

# inner disc: pale lavender, lightest at its centre
disc_c = radial(hexc("#FCF9FF"), hexc("#D7C3FF"), 0.42, 0.36, 0.52, box=ART_BOX)
disc_rgba = disc_c.convert("RGBA"); disc_rgba.putalpha(m_disc)
canvas = Image.alpha_composite(canvas, disc_rgba)

# note: deepest ink (near-black plum)
note_c = lgrad(hexc("#231740"), hexc("#170F2B"), hexc("#0E091B"), angle=62.0, stop=0.6, box=ART_BOX)
note_rgba = note_c.convert("RGBA"); note_rgba.putalpha(m_note)
canvas = Image.alpha_composite(canvas, note_rgba)

# ── 5. exports ───────────────────────────────────────────────────────────────
os.makedirs(ASSETS, exist_ok=True)
icon_png = os.path.join(ASSETS, "pixelplayer.png")
canvas.save(icon_png, "PNG")

# preview (light / dark)
prev = Image.new("RGB", (N * 2, N), (236, 236, 240))
prev.paste(Image.new("RGB", (N, N), (24, 24, 28)), (N, 0))
for i, ox in enumerate((0, N)):
    bgc = (236, 236, 240) if i == 0 else (24, 24, 28)
    comp = Image.alpha_composite(Image.new("RGBA", (N, N), bgc + (255,)), canvas)
    prev.paste(comp.convert("RGB"), (ox, 0))
prev.save(os.path.join(TMP, "icon_preview.png"))

# contact sheet at real small sizes on light & dark strips
sizes = [128, 64, 48, 32, 24, 16]
sheet = Image.new("RGB", (620, 190), (236, 236, 240))
sheet.paste(Image.new("RGB", (620, 95), (24, 24, 28)), (0, 95))
x = 16
for sz in sizes:
    ic = canvas.resize((sz, sz), Image.LANCZOS)
    for row, col in ((0, (236, 236, 240)), (95, (24, 24, 28))):
        bg = Image.new("RGBA", (sz, sz), col + (255,))
        cell = Image.alpha_composite(bg, ic).convert("RGB")
        sheet.paste(cell, (x, row + (95 - sz) // 2))
    x += sz + 26
sheet.save(os.path.join(TMP, "icon_sheet.png"))

ico_sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
ico_img = canvas.resize((256, 256), Image.LANCZOS)
ico_img.save(os.path.join(ASSETS, "pixelplayer.ico"), format="ICO", sizes=[(s, s) for s in ico_sizes])
print("written", icon_png, "and pixelplayer.ico", os.path.getsize(os.path.join(ASSETS, "pixelplayer.ico")), "bytes")
