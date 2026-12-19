"""Render the Discord Rich Presence art from the AmericanAI monogram geometry
(apps/desktop/src/components/Logo.tsx) for the Discord Developer Portal
(see docs/integrations/DISCORD_PRESENCE.md). Needs Pillow.
Usage: python docs/assets/discord/render.py docs/assets/discord"""
import math
import sys
from pathlib import Path

from PIL import Image, ImageDraw

SS = 4  # supersampling factor
NAVY = (0x11, 0x25, 0x4D, 255)
WHITE = (255, 255, 255, 255)
RED = (0xE5, 0x48, 0x4D, 255)
COBALT = (0x34, 0x66, 0xE8, 255)
SLATE = (0x3A, 0x41, 0x4D, 255)


def chevron(p0, p1, p2, width):
    """Outline polygon of a two-segment polyline with butt caps and a miter join."""
    w = width / 2

    def normal(a, b):
        dx, dy = b[0] - a[0], b[1] - a[1]
        l = math.hypot(dx, dy)
        return (-dy / l, dx / l), (dx / l, dy / l)

    n1, d1 = normal(p0, p1)
    n2, d2 = normal(p1, p2)

    def miter(sign):
        # Intersection of the two offset lines through p1.
        a = (p1[0] + sign * w * n1[0], p1[1] + sign * w * n1[1])
        b = (p1[0] + sign * w * n2[0], p1[1] + sign * w * n2[1])
        cross = d1[0] * d2[1] - d1[1] * d2[0]
        t = ((b[0] - a[0]) * d2[1] - (b[1] - a[1]) * d2[0]) / cross
        return (a[0] + t * d1[0], a[1] + t * d1[1])

    left = [(p0[0] + w * n1[0], p0[1] + w * n1[1]), miter(1), (p2[0] + w * n2[0], p2[1] + w * n2[1])]
    right = [(p2[0] - w * n2[0], p2[1] - w * n2[1]), miter(-1), (p0[0] - w * n1[0], p0[1] - w * n1[1])]
    return left + right


def scaled(points, s, off=(0, 0)):
    return [((x + off[0]) * s, (y + off[1]) * s) for x, y in points]


def logo(size, full_bleed=True):
    """The monogram. Full bleed: the navy tile fills the square (Discord
    crops it to its own rounded shape); otherwise the SVG's 64 px margin."""
    big = size * SS
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    if full_bleed:
        # Map the 896 tile (64..960) to the whole canvas.
        s = big / 896
        off = (-64, -64)
        d.rounded_rectangle([0, 0, big - 1, big - 1], radius=int(200 * s), fill=NAVY)
    else:
        s = big / 1024
        off = (0, 0)
        d.rounded_rectangle([64 * s, 64 * s, 960 * s, 960 * s], radius=int(200 * s), fill=NAVY)
    d.polygon(scaled(chevron((250, 742), (512, 250), (774, 742), 92), s, off), fill=WHITE)
    d.polygon(scaled(chevron((402, 742), (512, 536), (622, 742), 76), s, off), fill=RED)
    return img.resize((size, size), Image.LANCZOS)


def badge(size, fill, glyph):
    big = size * SS
    img = Image.new("RGBA", (big, big), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.ellipse([0, 0, big - 1, big - 1], fill=fill)
    glyph(d, big)
    return img.resize((size, size), Image.LANCZOS)


def pulse(d, big):
    """A heartbeat line: work in progress."""
    u = big / 512
    pts = [(104, 270), (190, 270), (228, 168), (290, 352), (326, 248), (408, 248)]
    pts = [(x * u, y * u) for x, y in pts]
    width = int(40 * u)
    d.line(pts, fill=WHITE, width=width, joint="curve")
    r = width / 2
    for x, y in (pts[0], pts[-1]):
        d.ellipse([x - r, y - r, x + r, y + r], fill=WHITE)


def moon(d, big):
    """A crescent: idle."""
    u = big / 512
    cx, cy, r = 256 * u, 256 * u, 150 * u
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=WHITE)
    ox, oy, orr = cx + 78 * u, cy - 64 * u, 128 * u
    d.ellipse([ox - orr, oy - orr, ox + orr, oy + orr], fill=SLATE)


def main(out):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    logo(1024).save(out / "americanai_logo.png", optimize=True)
    badge(512, COBALT, pulse).save(out / "working.png", optimize=True)
    badge(512, SLATE, moon).save(out / "idle.png", optimize=True)
    for name in ("americanai_logo.png", "working.png", "idle.png"):
        im = Image.open(out / name)
        print(name, im.size, im.mode)


if __name__ == "__main__":
    main(sys.argv[1])
