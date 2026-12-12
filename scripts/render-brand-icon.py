"""Compose the Phoenixgram icon from the pinned Telegram Desktop artwork."""

from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter


ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT.parent / "tdesktop-original/Telegram/Resources/art/icon512.png"
SIZE = 512
SCALE = 3


def plane_mask():
    # The original paper plane is white over a blue vertical gradient. Recover
    # its edge coverage from the red channel using a clean strip beside it.
    original = Image.open(SOURCE).convert("RGB")
    mask = Image.new("L", (SIZE, SIZE))
    for y in range(159, 381):
        red = original.getpixel((85, y))[0]
        for x in range(105, 373):
            foreground = original.getpixel((x, y))[0]
            coverage = min(255, max(0, round(255 * (foreground - red - 2) / (253 - red))))
            mask.putpixel((x, y), coverage)
    return mask


def background():
    n = SIZE * SCALE
    base = Image.new("RGBA", (n, n))
    draw = ImageDraw.Draw(base)
    stops = [(0.0, (231, 82, 50)), (0.50, (202, 53, 32)), (1.0, (233, 85, 49))]
    for y in range(n):
        t = y / (n - 1)
        (start, top), (end, bottom) = stops[:2] if t < stops[1][0] else stops[1:]
        mix = (t - start) / (end - start)
        color = tuple(round(a + (b - a) * mix) for a, b in zip(top, bottom))
        draw.line((0, y, n - 1, y), fill=(*color, 255))

    grid = Image.new("RGBA", base.size)
    grid_draw = ImageDraw.Draw(grid)
    for line in (72, 152, 232, 312, 392, 472):
        inset = line * SCALE
        grid_draw.line((inset, 0, inset, n), fill=(255, 215, 187, 66), width=SCALE)
    for line in (54, 117, 180, 243, 306, 369, 432, 495):
        inset = line * SCALE
        grid_draw.line((0, inset, n, inset), fill=(255, 215, 187, 60), width=SCALE)
    base = Image.alpha_composite(base, grid)

    radius = 132 * SCALE
    frame = (3 * SCALE, 3 * SCALE, n - 1 - 3 * SCALE, n - 1 - 3 * SCALE)
    rim = Image.new("RGBA", base.size)
    ImageDraw.Draw(rim).rounded_rectangle(
        frame, radius=radius, outline=(255, 183, 142, 175), width=4 * SCALE
    )
    base = Image.alpha_composite(base, rim)
    alpha = Image.new("L", base.size)
    ImageDraw.Draw(alpha).rounded_rectangle(frame, radius=radius, fill=255)
    base.putalpha(alpha)
    return base.resize((SIZE, SIZE), Image.Resampling.LANCZOS)


def main():
    icon = background()
    mask = plane_mask()
    shadow = Image.new("L", icon.size)
    shadow.paste(mask, (0, 3))
    shadow = shadow.filter(ImageFilter.GaussianBlur(5)).point(lambda opacity: opacity // 3)
    shadow = ImageChops.multiply(shadow, icon.getchannel("A"))
    layer = Image.new("RGBA", icon.size, (85, 21, 12))
    layer.putalpha(shadow)
    icon = Image.alpha_composite(icon, layer)
    layer = Image.new("RGBA", icon.size, (255, 255, 255))
    layer.putalpha(mask)
    icon = Image.alpha_composite(icon, layer)

    assets = ROOT / "assets"
    assets.mkdir(exist_ok=True)
    icon.save(assets / "phoenixgram-avatar.png")
    icon.save(assets / "phoenixgram.ico", sizes=[(n, n) for n in (16, 24, 32, 48, 64, 128, 256)])


if __name__ == "__main__":
    main()
