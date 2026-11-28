"""Genera el arte del instalador (Inno Setup) de BatteryHub o Esme.

    python installer/make_art.py batteryhub <carpeta_salida>
    python installer/make_art.py esme <carpeta_salida> <ruta a esme.ico>

Salida: side-*.png (paneles de Bienvenida/Final, 164x314 a 100 %), small-*.png (55x55) y
back-*.png (fondo sutil de las páginas). Solo hace falta Pillow; los PNG ya generados están
en el repo, así que compilar el instalador no requiere Python.
"""
import math
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

FONTS = Path(r"C:\Windows\Fonts")
SCALES = [(100, 1.0), (125, 1.25), (150, 1.5), (200, 2.0)]


def font(name, size):
    for n in name:
        p = FONTS / n
        if p.exists():
            return ImageFont.truetype(str(p), size)
    return ImageFont.load_default()


def vgrad(w, h, top, bottom):
    im = Image.new("RGBA", (w, h))
    d = ImageDraw.Draw(im)
    for y in range(h):
        t = y / max(1, h - 1)
        c = tuple(int(top[i] + (bottom[i] - top[i]) * t) for i in range(3)) + (255,)
        d.line([(0, y), (w, y)], fill=c)
    return im


def glow(size, center, radius, color, alpha):
    w, h = size
    layer = Image.new("RGBA", size, (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    cx, cy = center
    d.ellipse([cx - radius, cy - radius, cx + radius, cy + radius], fill=color + (alpha,))
    return layer.filter(ImageFilter.GaussianBlur(radius * 0.6))


def text_center(d, cx, y, s, f, fill):
    w = d.textlength(s, font=f)
    d.text((cx - w / 2, y), s, font=f, fill=fill)


# ---------------------------------------------------------------- BatteryHub
BH_BG_TOP, BH_BG_BOT = (30, 33, 38), (16, 18, 21)
BH_GREEN = (61, 203, 95)
DEVICE_DOTS = [(224, 168, 0), (72, 104, 224), (46, 178, 80), (240, 241, 245), (176, 140, 255)]


def bh_battery(d, x, y, w, h, k, level=0.78):
    r = 10 * k
    d.rounded_rectangle([x, y, x + w, y + h], radius=r, outline=(235, 238, 242), width=max(2, int(4 * k)))
    nub_w, nub_h = 7 * k, h * 0.36
    d.rounded_rectangle([x + w + 2 * k, y + (h - nub_h) / 2, x + w + 2 * k + nub_w, y + (h + nub_h) / 2],
                        radius=3 * k, fill=(235, 238, 242))
    pad = 8 * k
    inner_w = w - 2 * pad
    d.rounded_rectangle([x + pad, y + pad, x + pad + inner_w * level, y + h - pad], radius=5 * k, fill=BH_GREEN)


def bh_side(k):
    w, h = int(164 * k), int(314 * k)
    im = vgrad(w, h, BH_BG_TOP, BH_BG_BOT)
    im.alpha_composite(glow((w, h), (w * 0.5, h * 0.36), 70 * k, BH_GREEN, 90))
    d = ImageDraw.Draw(im)
    bw, bh = 92 * k, 46 * k
    bh_battery(d, (w - bw) / 2 - 4 * k, h * 0.36 - bh / 2, bw, bh, k)
    # bolt over the battery
    f_title = font(["segoeuisb.ttf", "seguisb.ttf", "segoeuib.ttf"], int(21 * k))
    f_sub = font(["segoeui.ttf"], int(10.5 * k))
    text_center(d, w / 2, h * 0.56, "BatteryHub", f_title, (242, 244, 247))
    text_center(d, w / 2, h * 0.56 + 28 * k, "Tus baterías, a la vista", f_sub, (150, 156, 166))
    # palette dots: one colour per device type
    r, gap = 4.2 * k, 13 * k
    x0 = w / 2 - gap * (len(DEVICE_DOTS) - 1) / 2
    for i, c in enumerate(DEVICE_DOTS):
        cx, cy = x0 + i * gap, h * 0.56 + 56 * k
        d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=c)
    # level bars at the bottom
    bars = [0.35, 0.55, 0.8, 0.62, 0.9, 0.48, 0.7]
    bwid = 9 * k
    base = h - 18 * k
    for i, v in enumerate(bars):
        bx = 18 * k + i * (bwid + 9 * k)
        d.rounded_rectangle([bx, base - 46 * k * v, bx + bwid, base], radius=3 * k,
                            fill=(BH_GREEN[0], BH_GREEN[1], BH_GREEN[2], int(70 + 120 * v)))
    return im


def bh_small(k):
    s = int(55 * k)
    im = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle([0, 0, s - 1, s - 1], radius=12 * k, fill=(28, 31, 36, 255))
    bh_battery(d, 9 * k, 17 * k, 32 * k, 21 * k, k * 0.5, 0.8)
    return im


def bh_back(k):
    w, h = int(600 * k), int(440 * k)
    im = Image.new("RGBA", (w, h), (21, 23, 27, 255))
    im.alpha_composite(glow((w, h), (w * 1.02, h * 1.05), 170 * k, BH_GREEN, 40))
    im.alpha_composite(glow((w, h), (w * -0.05, h * -0.1), 120 * k, (72, 104, 224), 22))
    return im


# ---------------------------------------------------------------------- Esme
ES_BG_TOP, ES_BG_BOT = (20, 22, 34), (9, 10, 16)
ES_AMBER, ES_BLUE = (255, 181, 71), (70, 120, 255)


def es_side(k, icon):
    w, h = int(164 * k), int(314 * k)
    im = vgrad(w, h, ES_BG_TOP, ES_BG_BOT)
    im.alpha_composite(glow((w, h), (w * 0.35, h * 0.40), 60 * k, ES_BLUE, 80))
    im.alpha_composite(glow((w, h), (w * 0.68, h * 0.44), 60 * k, ES_AMBER, 70))
    d = ImageDraw.Draw(im)
    # the notch pill at the top
    pw, ph = 92 * k, 22 * k
    px, py = (w - pw) / 2, 22 * k
    d.rounded_rectangle([px, py, px + pw, py + ph], radius=ph / 2, fill=(0, 0, 0, 255),
                        outline=(255, 181, 71, 150), width=max(1, int(1.4 * k)))
    for i, c in enumerate([(255, 181, 71), (255, 255, 255)]):
        cx = px + ph / 2 + 4 * k + i * 9 * k
        d.ellipse([cx - 3 * k, py + ph / 2 - 3 * k, cx + 3 * k, py + ph / 2 + 3 * k], fill=c)
    isz = int(96 * k)
    ic = icon.resize((isz, isz), Image.LANCZOS)
    im.alpha_composite(ic, (int((w - isz) / 2), int(h * 0.40 - isz / 2)))
    f_title = font(["segoeuisb.ttf", "seguisb.ttf", "segoeuib.ttf"], int(26 * k))
    f_sub = font(["segoeui.ttf"], int(10.5 * k))
    text_center(d, w / 2, h * 0.60, "Esme", f_title, (245, 245, 250))
    text_center(d, w / 2, h * 0.60 + 34 * k, "Tu barra dinámica", f_sub, (160, 164, 182))
    # light line (like the notch's linea de luz)
    line = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    ld = ImageDraw.Draw(line)
    for x in range(int(24 * k), int(w - 24 * k)):
        t = (x - 24 * k) / (w - 48 * k)
        c = tuple(int(ES_BLUE[i] + (ES_AMBER[i] - ES_BLUE[i]) * t) for i in range(3))
        a = int(220 * math.sin(math.pi * t))
        ld.line([(x, h - 30 * k), (x, h - 30 * k + max(1, 2 * k))], fill=c + (a,))
    im.alpha_composite(line)
    return im


def es_small(k, icon):
    s = int(55 * k)
    return icon.resize((s, s), Image.LANCZOS)


def es_back(k):
    w, h = int(600 * k), int(440 * k)
    im = Image.new("RGBA", (w, h), (15, 16, 24, 255))
    im.alpha_composite(glow((w, h), (w * 1.0, h * 1.05), 160 * k, ES_AMBER, 34))
    im.alpha_composite(glow((w, h), (w * 0.0, h * -0.05), 140 * k, ES_BLUE, 30))
    return im


def main():
    app, out = sys.argv[1], Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    icon = None
    if app == "esme":
        ico = Image.open(sys.argv[3])
        ico.size = (256, 256)
        icon = ico.convert("RGBA")
    for pct, k in SCALES:
        if app == "batteryhub":
            side, small, back = bh_side(k), bh_small(k), bh_back(k)
        else:
            side, small, back = es_side(k, icon), es_small(k, icon), es_back(k)
        side.convert("RGB").save(out / f"side-{pct}.png")
        small.save(out / f"small-{pct}.png")
        back.convert("RGB").save(out / f"back-{pct}.png")
    print("ok", out)


if __name__ == "__main__":
    main()
