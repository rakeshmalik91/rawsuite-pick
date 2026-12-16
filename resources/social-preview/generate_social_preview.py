"""Generate the GitHub social preview (Open Graph) card for RawSuite: Pick.

Spec (GitHub repo-card template): 1280x640 PNG. All important content is kept
inside a safe area inset of >=80px horizontally / >=52px vertically, so nothing
is cropped when GitHub/X/Discord re-crop the card. Matches the RawSuite: Develop
card series (same layout, red "P" accent).

Run:  python resources/social-preview/generate_social_preview.py
Out:  .github/social-preview.png  (upload via repo Settings > General > Social preview)
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageEnhance, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / ".github" / "social-preview.png"
ICON = ROOT / "resources/icons/rawsuite-pick-1024.png"
PHOTO = ROOT / "resources/media/ss1.jpg"
# Central loupe photo inside the ss1.jpg app screenshot (fractions of w/h).
PHOTO_BOX = (0.341, 0.092, 0.597, 0.799)

W, H = 1280, 640
SAFE_L, SAFE_T, SAFE_R, SAFE_B = 96, 56, 1184, 584
CX = W // 2

INK = (226, 232, 240)
MUTED = (148, 163, 184)
FAINT = (100, 116, 139)
ACCENT = (248, 113, 113)        # brightened #EF4444 (icon "P") for dark bg
YELLOW, ROSE, SKY = (251, 191, 36), (244, 63, 94), (56, 189, 248)

FONT_DIR = Path("C:/Windows/Fonts")


def font(name, size):
    for candidate in (FONT_DIR / name, FONT_DIR / "arialbd.ttf", FONT_DIR / "arial.ttf"):
        if candidate.exists():
            return ImageFont.truetype(str(candidate), size)
    return ImageFont.load_default()


def text_w(draw, text, fnt):
    return draw.textlength(text, font=fnt)


def center_text(draw, y, text, fnt, fill):
    w = text_w(draw, text, fnt)
    draw.text((CX - w / 2, y), text, font=fnt, fill=fill)
    return w


def gradient_bg():
    """Diagonal obsidian gradient matching the app icon (#12151E -> #1E2331)."""
    small = Image.new("RGB", (160, 80))
    px = small.load()
    c1, c2 = (11, 15, 23), (30, 35, 49)
    for y in range(80):
        for x in range(160):
            t = (x + y) / (160 + 80)
            px[x, y] = tuple(int(a + (b - a) * t) for a, b in zip(c1, c2))
    return small.resize((W, H), Image.BICUBIC)


def photo_texture():
    """Heavily darkened/blurred loupe photo from the app screenshot as a backdrop."""
    im = Image.open(PHOTO).convert("RGB")
    w, h = im.size
    x0, y0, x1, y1 = PHOTO_BOX
    im = im.crop((int(w * x0), int(h * y0), int(w * x1), int(h * y1)))
    im = im.resize((W, H), Image.LANCZOS)
    im = ImageEnhance.Brightness(im).enhance(0.5)
    im = ImageEnhance.Color(im).enhance(0.8)
    return im.filter(ImageFilter.GaussianBlur(4))


def main():
    canvas = gradient_bg()
    canvas = Image.blend(canvas, photo_texture(), 0.27).convert("RGBA")

    # Soft dark radial behind the centred stack so text stays legible over the photo.
    shade = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    sd = ImageDraw.Draw(shade)
    sd.ellipse([CX - 560, -140, CX + 560, H + 140], fill=(9, 12, 20, 165))
    shade = shade.filter(ImageFilter.GaussianBlur(90))
    canvas = Image.alpha_composite(canvas, shade)

    # Red glow behind the icon.
    glow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    gd.ellipse([CX - 150, 30, CX + 150, 330], fill=(239, 68, 68, 50))
    glow = glow.filter(ImageFilter.GaussianBlur(60))
    canvas = Image.alpha_composite(canvas, glow)

    draw = ImageDraw.Draw(canvas)

    # Viewfinder corner brackets inside the safe area (echoes the app icon).
    bracket, blen, bw = (148, 163, 184, 110), 38, 5
    corners = [
        (SAFE_L, SAFE_T, 1, 1), (SAFE_R, SAFE_T, -1, 1),
        (SAFE_L, SAFE_B, 1, -1), (SAFE_R, SAFE_B, -1, -1),
    ]
    for x, y, sx, sy in corners:
        draw.line([(x, y), (x + sx * blen, y)], fill=bracket, width=bw)
        draw.line([(x, y), (x, y + sy * blen)], fill=bracket, width=bw)

    # App icon, centred (template layout: logo / title / description).
    icon_size = 184
    icon = Image.open(ICON).convert("RGBA").resize((icon_size, icon_size), Image.LANCZOS)
    ix, iy = CX - icon_size // 2, 62
    shadow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle(
        [ix - 4, iy + 10, ix + icon_size + 4, iy + icon_size + 14], radius=38, fill=(0, 0, 0, 130))
    canvas = Image.alpha_composite(canvas, shadow.filter(ImageFilter.GaussianBlur(14)))
    canvas.alpha_composite(icon, (ix, iy))
    draw = ImageDraw.Draw(canvas)

    # Title: white "RawSuite:" + icon-red "Pick".
    title_font = font("segoeuib.ttf", 88)
    t1, t2 = "RawSuite: ", "Pick"
    w1, w2 = text_w(draw, t1, title_font), text_w(draw, t2, title_font)
    tx = CX - (w1 + w2) / 2
    ty = iy + icon_size + 18
    draw.text((tx, ty), t1, font=title_font, fill=(255, 255, 255))
    draw.text((tx + w1, ty), t2, font=title_font, fill=ACCENT)

    # Prism spectrum divider (yellow / rose / sky, as in the icon).
    dy, dw, dh, gap, slant = ty + 120, 84, 14, 12, 11
    x = CX - (3 * dw + 2 * gap) // 2
    for color in (YELLOW, ROSE, SKY):
        draw.polygon([(x + slant, dy), (x + dw, dy), (x + dw - slant, dy + dh), (x, dy + dh)], fill=color)
        x += dw + gap

    # Tagline + feature line.
    center_text(draw, dy + 32, "High-performance GPU RAW & photo culling app",
                font("segoeui.ttf", 38), INK)
    center_text(draw, dy + 88, "Instant navigation  ·  25,000+ files  ·  AI burst grouping",
                font("segoeui.ttf", 28), MUTED)

    # Repository path, small and muted.
    center_text(draw, SAFE_B - 30, "github.com/rakeshmalik91/rawsuite-pick",
                font("segoeui.ttf", 21), FAINT)

    OUT.parent.mkdir(parents=True, exist_ok=True)
    canvas.convert("RGB").save(OUT, optimize=True)
    print(f"wrote {OUT}  {W}x{H}  {OUT.stat().st_size / 1024:.0f} KiB")


if __name__ == "__main__":
    main()
