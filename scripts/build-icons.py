# Draws the icons of Facile (assets/icon.svg) as PNG files, for installable applications.
import sys
from PIL import Image, ImageDraw

A, B = (0x7c, 0x5c, 0xff), (0x00, 0xd4, 0xff)
# M20 46V18h24v7H28v5h13v7H28v9z, in the 64x64 box of the SVG.
F = [(20, 46), (20, 18), (44, 18), (44, 25), (28, 25), (28, 30), (41, 30), (41, 37), (28, 37), (28, 46)]

def gradient(n):
    img = Image.new("RGB", (n, n))
    px = img.load()
    for y in range(n):
        for x in range(n):
            t = (x + y) / (2 * (n - 1))
            px[x, y] = tuple(round(a + (b - a) * t) for a, b in zip(A, B))
    return img

def icon(size, rounded, scale):
    n = size * 4
    img = gradient(n).convert("RGBA")
    if rounded:
        mask = Image.new("L", (n, n), 0)
        ImageDraw.Draw(mask).rounded_rectangle([0, 0, n - 1, n - 1], radius=n * 16 // 64, fill=255)
        img.putalpha(mask)
    k = n / 64
    pts = [((32 + (x - 32) * scale) * k, (32 + (y - 32) * scale) * k) for x, y in F]
    ImageDraw.Draw(img).polygon(pts, fill=(255, 255, 255, 255))
    out = img.resize((size, size), Image.LANCZOS)
    return out if rounded else out.convert("RGB")

out = sys.argv[1]
icon(192, True, 1).save(f"{out}/icon-192.png", optimize=True)
icon(512, True, 1).save(f"{out}/icon-512.png", optimize=True)
# Maskable: the whole square is painted, the letter stays in the safe zone.
icon(512, False, 0.72).save(f"{out}/icon-maskable-512.png", optimize=True)
icon(180, False, 0.9).save(f"{out}/apple-touch-icon.png", optimize=True)
