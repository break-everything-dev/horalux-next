#!/usr/bin/env python3
"""Design checks for Horalux's built-in styles.

Works on the frames that ``style-lab`` renders (see ``tools/style-lab``)::

    tools/stylelab.py backgrounds                 # out/lab/bg/*.png (procedural, deterministic)
    tools/stylelab.py check FRAMES [--json F] [--scale 1] [--only id,id]
    tools/stylelab.py sheet FRAMES --style ID [--scale 1] [--out F.png]
    tools/stylelab.py compare BEFORE.json AFTER.json

The legibility check composites every frame over a set of hard backgrounds
(pure white, black and mid grey, a busy high-contrast "photo", a bright sky
wallpaper, a dark-blue Plasma-like gradient, saturated colours). For each
one it finds the ink (the probe frame's alpha: glyphs, hands, lit dots) and
a thin ring of pixels just outside it (0.5-2.5 logical px beyond the anti-aliased edge: where an outline, a
halo or a panel must separate the ink from the wallpaper). Each ring pixel
gets the WCAG contrast ratio between it and the local ink colour; each
pixel at the inner edge of the ring keeps the best ratio found within
~1.5 px outwards (a thin outline or halo is enough). It reports the 10th
percentile of those ("p10": 90 % of the ink's edge is at
least this contrasted). 3.0 is the WCAG minimum for large text and UI
parts; below ~2 the clock is hard to read; ~1 means it vanishes.

Needs Python 3, numpy, scipy and Pillow. Backgrounds are generated here, so
no third-party image is used.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy import ndimage

ROOT = Path(__file__).resolve().parent.parent
LAB = ROOT / "out" / "lab"
BG_DIR = LAB / "bg"
BG_W, BG_H = 1600, 1000

# Backgrounds, in report order. "busy" ones are sampled at several places.
FLAT = {
    "white": (255, 255, 255),
    "grey": (128, 128, 128),
    "black": (0, 0, 0),
    "red": (224, 27, 36),
    "yellow": (246, 211, 45),
    "green": (46, 194, 126),
    "blue": (28, 113, 216),
}
BUSY = ["busy", "sky", "plasma"]
ALL_BGS = ["white", "grey", "black", "busy", "sky", "plasma", "red", "yellow", "green", "blue"]
SHEET_BGS = ["white", "grey", "black", "busy", "sky", "plasma", "yellow"]


# --------------------------------------------------------------------------- backgrounds


def _noise(rng: np.random.Generator, h: int, w: int, octaves: list[tuple[int, float]]) -> np.ndarray:
    """Smooth value noise in [0, 1]: random grids, upsampled bicubically, summed."""
    acc = np.zeros((h, w), np.float32)
    total = 0.0
    for cells, amp in octaves:
        gh, gw = max(2, h * cells // w), cells
        grid = rng.random((gh, gw)).astype(np.float32)
        img = Image.fromarray((grid * 255).astype(np.uint8)).resize((w, h), Image.BICUBIC)
        acc += np.asarray(img, np.float32) / 255.0 * amp
        total += amp
    return acc / total


def _mix(a, b, t):
    t = np.clip(t, 0, 1)[..., None]
    return np.asarray(a, np.float32) * (1 - t) + np.asarray(b, np.float32) * t


def bg_busy(w: int = BG_W, h: int = BG_H) -> np.ndarray:
    """A high-contrast 'photo': bokeh discs, hard shapes, bright and dark lines."""
    rng = np.random.default_rng(7)
    n = _noise(rng, h, w, [(6, 1.0), (14, 0.5)])
    img = _mix((30, 38, 52), (232, 226, 210), n * 1.3 - 0.15)
    pil = Image.fromarray(img.astype(np.uint8)).convert("RGBA")
    layer = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    palette = [(250, 250, 245), (12, 12, 16), (255, 200, 60), (40, 90, 200), (220, 50, 60), (60, 170, 90),
               (245, 245, 255), (5, 5, 5)]
    for _ in range(260):
        cx, cy = rng.random() * w, rng.random() * h
        r = 6 + rng.random() ** 2 * 90
        c = palette[rng.integers(len(palette))]
        a = int(150 + rng.random() * 105)
        if rng.random() < 0.6:
            d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=(*c, a))
        else:
            d.rectangle((cx - r, cy - r * 0.4, cx + r * 1.6, cy + r * 0.4), fill=(*c, a))
    pil = Image.alpha_composite(pil, layer)
    # Half of the shapes soft (out of focus), half sharp.
    soft = np.asarray(pil.filter(__import__("PIL.ImageFilter", fromlist=["x"]).GaussianBlur(6)), np.float32)
    sharp = np.asarray(pil, np.float32)
    m = _noise(rng, h, w, [(5, 1.0)])[..., None]
    img = sharp * (m > 0.5) + soft * (m <= 0.5)
    pil = Image.fromarray(img.astype(np.uint8)).convert("RGB")
    d = ImageDraw.Draw(pil)
    for _ in range(70):
        x0, y0 = rng.random() * w, rng.random() * h
        ang, ln = rng.random() * math.pi, 80 + rng.random() * 500
        c = (250, 250, 250) if rng.random() < 0.5 else (8, 8, 8)
        d.line((x0, y0, x0 + math.cos(ang) * ln, y0 + math.sin(ang) * ln), fill=c,
               width=int(1 + rng.random() * 5))
    # Venetian-blind stripes in one band: the hardest case for thin type.
    a = np.asarray(pil, np.float32)
    ys = np.arange(h)[:, None]
    stripes = ((ys // 7) % 2 == 0) & (np.arange(w)[None, :] > w * 0.55) & (ys > h * 0.08) & (ys < h * 0.3)
    a[stripes] = a[stripes] * 0.25 + 255 * 0.75
    return a.astype(np.uint8)


def bg_sky(w: int = BG_W, h: int = BG_H) -> np.ndarray:
    """A bright landscape wallpaper: blue sky, white cumulus, hills, meadow."""
    rng = np.random.default_rng(11)
    y = np.linspace(0, 1, h)[:, None].repeat(w, 1)
    x = np.linspace(0, 1, w)[None, :].repeat(h, 0)
    sky = _mix((58, 128, 214), (196, 224, 246), (y / 0.65) ** 1.2)
    sun = np.exp(-(((x - 0.18) ** 2) / 0.02 + ((y - 0.12) ** 2) / 0.02))
    sky = _mix(sky, (255, 250, 232), sun * 0.8)
    cl = _noise(rng, h, w, [(5, 1.0), (11, 0.6), (27, 0.3), (60, 0.12)])
    band = np.exp(-((y - 0.2) ** 2) / 0.06)
    dens = np.clip((cl - 0.42) * 3.5, 0, 1) * band
    shade = np.clip(1.0 - (y - 0.15) * 0.6, 0.75, 1.0)
    cloud = np.stack([shade * 250, shade * 251, shade * 255], -1)
    img = sky * (1 - dens[..., None]) + cloud * dens[..., None]
    ridge = 0.62 + 0.06 * (_noise(rng, 1, w, [(4, 1.0), (13, 0.4)])[0] - 0.5) * 2
    hills = y > ridge[None, :]
    img[hills] = _mix((88, 120, 104), (66, 104, 74), (y[hills] - 0.6) * 4)
    ridge2 = 0.72 + 0.05 * (_noise(rng, 1, w, [(3, 1.0), (9, 0.3)])[0] - 0.5) * 2
    meadow = y > ridge2[None, :]
    grass = _noise(rng, h, w, [(40, 1.0), (120, 0.6)])
    img[meadow] = _mix((120, 176, 60), (64, 128, 40), grass[meadow] * 0.7 + (y[meadow] - 0.72))
    return np.clip(img, 0, 255).astype(np.uint8)


def bg_plasma(w: int = BG_W, h: int = BG_H) -> np.ndarray:
    """A dark blue gradient with soft light sweeps, like a default dark desktop."""
    rng = np.random.default_rng(3)
    y = np.linspace(0, 1, h)[:, None].repeat(w, 1)
    x = np.linspace(0, 1, w)[None, :].repeat(h, 0)
    img = _mix((10, 20, 48), (28, 58, 128), x * 0.55 + y * 0.45)
    for k, (cx, cy, s, c) in enumerate([(0.7, 0.35, 0.10, (60, 110, 220)), (0.25, 0.8, 0.12, (90, 60, 170)),
                                        (0.95, 0.9, 0.08, (40, 150, 200))]):
        d = (x - cx) * 0.9 + (y - cy) * 0.5
        sweep = np.exp(-(d ** 2) / (2 * (s * 0.6) ** 2))
        img = _mix(img, c, sweep * (0.55 - 0.1 * k))
    img += (_noise(rng, h, w, [(8, 1.0)])[..., None] - 0.5) * 18
    return np.clip(img, 0, 255).astype(np.uint8)


def make_backgrounds() -> None:
    BG_DIR.mkdir(parents=True, exist_ok=True)
    for name, fn in [("busy", bg_busy), ("sky", bg_sky), ("plasma", bg_plasma)]:
        Image.fromarray(fn()).save(BG_DIR / f"{name}.png")
        print("wrote", BG_DIR / f"{name}.png")


_bg_cache: dict[str, np.ndarray] = {}


def background(name: str) -> np.ndarray:
    if name in FLAT:
        return np.array(FLAT[name], np.float32)
    if name not in _bg_cache:
        p = BG_DIR / f"{name}.png"
        if not p.exists():
            make_backgrounds()
        _bg_cache[name] = np.asarray(Image.open(p).convert("RGB"), np.float32)
    return _bg_cache[name]


# Where on the busy backgrounds the clock is placed (fractions of the free area).
PLACES = {
    "busy": [(0.1, 0.1), (0.8, 0.12), (0.35, 0.55), (0.65, 0.4), (0.15, 0.8), (0.9, 0.85)],
    "sky": [(0.92, 0.05), (0.6, 0.2), (0.85, 0.3), (0.3, 0.25), (0.1, 0.05)],
    "plasma": [(0.92, 0.05), (0.6, 0.4), (0.1, 0.85)],
}


def patch(name: str, w: int, h: int, place: tuple[float, float] = (0.92, 0.05)) -> np.ndarray:
    """A w x h piece of a background (flat colours are filled)."""
    bg = background(name)
    if bg.ndim == 1:
        return np.broadcast_to(bg, (h, w, 3)).copy()
    bh, bw = bg.shape[:2]
    if w > bw or h > bh:
        bg = np.asarray(Image.fromarray(bg.astype(np.uint8)).resize((max(w, bw), max(h, bh))), np.float32)
        bh, bw = bg.shape[:2]
    x = int((bw - w) * place[0])
    y = int((bh - h) * place[1])
    return bg[y:y + h, x:x + w].copy()


# --------------------------------------------------------------------------- frames


def load_rgba(path: Path) -> np.ndarray:
    return np.asarray(Image.open(path).convert("RGBA"), np.float32) / 255.0


def composite(frame: np.ndarray, bg: np.ndarray) -> np.ndarray:
    """Straight-alpha frame over an opaque background (0-255 floats)."""
    a = frame[..., 3:4]
    return frame[..., :3] * 255.0 * a + bg * (1 - a)


def luminance(rgb: np.ndarray) -> np.ndarray:
    c = rgb / 255.0
    lin = np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)
    return lin[..., 0] * 0.2126 + lin[..., 1] * 0.7152 + lin[..., 2] * 0.0722


def edge_contrast(img: np.ndarray, ink_alpha: np.ndarray, scale: float) -> np.ndarray:
    """Contrast ratios of the ring pixels just outside the ink against the
    local ink luminance. Empty if there is no ink."""
    any_ink = ink_alpha > 0.05
    core = (ink_alpha > 0.6).astype(np.float32)
    if core.sum() < 4:
        return np.empty(0)
    dist = ndimage.distance_transform_edt(~any_ink)
    r1, r2 = 0.5 * scale, 2.5 * scale
    ring = (dist > r1) & (dist <= r2 + 0.01)
    lum = luminance(img)
    win = int(2 * r2 + 5) | 1
    li = np.zeros_like(lum)
    have = np.zeros(lum.shape, bool)
    for w in (win, win * 3):
        num = ndimage.uniform_filter(lum * core, w)
        den = ndimage.uniform_filter(core, w)
        ok = (den > 1e-4) & ~have
        li[ok] = num[ok] / den[ok]
        have |= ok
    cr = np.zeros_like(lum)
    hi, lo = np.maximum(lum, li), np.minimum(lum, li)
    cr[ring & have] = ((hi + 0.05) / (lo + 0.05))[ring & have]
    # Each pixel right at the edge counts the best separation found within
    # ~1.5 px outwards: a thin outline or halo is enough, wherever it sits.
    best = ndimage.maximum_filter(cr, size=int(2 * scale) + 1)
    inner = (dist > r1) & (dist <= r1 + 1.0 * scale) & have
    return best[inner]


def frames_index(frames: Path) -> list[dict]:
    return json.loads((frames / "index.json").read_text())


def check(frames: Path, scale: float, only: list[str] | None) -> dict:
    """{style: {config: {bg: [p10, p50]}}}"""
    result: dict = {}
    for st in frames_index(frames):
        sid = st["id"]
        if only and sid not in only:
            continue
        result[sid] = {}
        for stem in st["frames"]:
            cfg, s = stem.rsplit("@", 1)
            if float(s.rstrip("x")) != scale:
                continue
            f = load_rgba(frames / sid / f"{stem}.png")
            p = load_rgba(frames / sid / f"{stem}.probe.png")[..., 3]
            h, w = f.shape[:2]
            row = {}
            for bg in ALL_BGS:
                vals = []
                for place in PLACES.get(bg, [(0.5, 0.5)]):
                    img = composite(f, patch(bg, w, h, place))
                    vals.append(edge_contrast(img, p, scale))
                v = np.concatenate(vals)
                row[bg] = [round(float(np.percentile(v, 10)), 2), round(float(np.percentile(v, 50)), 2)] \
                    if v.size else [0.0, 0.0]
            result[sid][cfg] = row
    return result


def summarize(res: dict, threshold: float = 3.0) -> str:
    """One line per style: the worst p10 over the digital configurations and
    over every face, then the worst face per background."""
    lines = []
    head = f"{'style':14} {'digi':>5} {'all':>5}  " + " ".join(f"{b[:6]:>6}" for b in ALL_BGS) + "  worst"
    lines.append(head)
    for sid, cfgs in res.items():
        per_bg = {bg: min(c[bg][0] for c in cfgs.values()) for bg in ALL_BGS}
        digi = min((c[bg][0] for k, c in cfgs.items() if k.startswith("d-") for bg in ALL_BGS), default=0)
        worst_cfg = min(cfgs, key=lambda c: min(cfgs[c][bg][0] for bg in ALL_BGS))
        worst_bg = min(ALL_BGS, key=lambda b: cfgs[worst_cfg][b][0])
        mn = min(per_bg.values())
        flag = " !" if mn < threshold else ""
        lines.append(f"{sid:14} {digi:5.2f} {mn:5.2f}  " + " ".join(f"{per_bg[b]:6.2f}" for b in ALL_BGS)
                     + f"  {worst_cfg}/{worst_bg}{flag}")
    return "\n".join(lines)


# --------------------------------------------------------------------------- sheets


def _font(size: int) -> ImageFont.FreeTypeFont:
    for f in ["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"]:
        if Path(f).exists():
            return ImageFont.truetype(f, size)
    return ImageFont.load_default()


def sheet(frames: Path, style: str, scale: float, out: Path, bgs: list[str] = SHEET_BGS) -> None:
    st = next(s for s in frames_index(frames) if s["id"] == style)
    stems = [k for k in st["frames"] if float(k.rsplit("@", 1)[1].rstrip("x")) == scale]
    imgs = [(k.rsplit("@", 1)[0], load_rgba(frames / style / f"{k}.png")) for k in stems]
    pad = int(12 * scale)
    col_w = max(i.shape[1] for _, i in imgs) + 2 * pad
    label_w = 110
    rows_h = [i.shape[0] + 2 * pad for _, i in imgs]
    W, H = label_w + col_w * len(bgs), sum(rows_h) + 24
    canvas = Image.new("RGB", (W, H), (34, 34, 38))
    d = ImageDraw.Draw(canvas)
    for j, bg in enumerate(bgs):
        d.text((label_w + j * col_w + 6, 4), bg, fill=(220, 220, 220), font=_font(13))
    y = 24
    for (cfg, f), rh in zip(imgs, rows_h):
        d.text((6, y + 6), cfg, fill=(220, 220, 220), font=_font(13))
        for j, bg in enumerate(bgs):
            bgp = patch(bg, col_w, rh, PLACES.get(bg, [(0.5, 0.5)])[0])
            fh, fw = f.shape[:2]
            ox, oy = (col_w - fw) // 2, (rh - fh) // 2
            region = bgp[oy:oy + fh, ox:ox + fw]
            bgp[oy:oy + fh, ox:ox + fw] = composite(f, region)
            canvas.paste(Image.fromarray(np.clip(bgp, 0, 255).astype(np.uint8)), (label_w + j * col_w, y))
        y += rh
    canvas.save(out)
    print("wrote", out)


def overview(frames: Path, styles: list[str], configs: list[str], scale: float, bg: str, out: Path) -> None:
    """Rows: styles; columns: configurations; one background."""
    idx = {s["id"]: s for s in frames_index(frames)}
    pad = int(10 * scale)
    tag = f"@{scale:g}x"
    imgs = {(s, c): load_rgba(frames / s / f"{c}{tag}.png") for s in styles for c in configs
            if f"{c}{tag}" in idx[s]["frames"]}
    col_w = [max(imgs[(s, c)].shape[1] for s in styles if (s, c) in imgs) + 2 * pad for c in configs]
    row_h = [max(imgs[(s, c)].shape[0] for c in configs if (s, c) in imgs) + 2 * pad for s in styles]
    label_w = 120
    W, H = label_w + sum(col_w), sum(row_h)
    canvas = Image.new("RGB", (W, H), (34, 34, 38))
    canvas.paste(Image.fromarray(np.clip(patch(bg, W - label_w, H, (0.5, 0.0)), 0, 255).astype(np.uint8)),
                 (label_w, 0))
    d = ImageDraw.Draw(canvas)
    y = 0
    for s, rh in zip(styles, row_h):
        d.text((6, y + 6), idx[s]["name"], fill=(230, 230, 230), font=_font(13))
        x = label_w
        for c, cw in zip(configs, col_w):
            if (s, c) in imgs:
                f = imgs[(s, c)]
                fh, fw = f.shape[:2]
                ox, oy = x + (cw - fw) // 2, y + (rh - fh) // 2
                region = np.asarray(canvas, np.float32)[oy:oy + fh, ox:ox + fw]
                canvas.paste(Image.fromarray(np.clip(composite(f, region), 0, 255).astype(np.uint8)), (ox, oy))
            x += cw
        y += rh
    canvas.save(out)
    print("wrote", out)


# --------------------------------------------------------------------------- main


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("backgrounds")
    c = sub.add_parser("check")
    c.add_argument("frames", type=Path)
    c.add_argument("--json", type=Path)
    c.add_argument("--scale", type=float, default=1.0)
    c.add_argument("--only")
    s = sub.add_parser("sheet")
    s.add_argument("frames", type=Path)
    s.add_argument("--style", required=True)
    s.add_argument("--scale", type=float, default=1.0)
    s.add_argument("--out", type=Path)
    s.add_argument("--bgs")
    o = sub.add_parser("overview")
    o.add_argument("frames", type=Path)
    o.add_argument("--styles")
    o.add_argument("--configs", default="d-full,d-12h,a-quarters,b-bcd,w-sentence,w-grid")
    o.add_argument("--scale", type=float, default=1.0)
    o.add_argument("--bg", default="plasma")
    o.add_argument("--per", type=int, default=7)
    m = sub.add_parser("compare")
    m.add_argument("before", type=Path)
    m.add_argument("after", type=Path)
    a = ap.parse_args()
    if a.cmd == "backgrounds":
        make_backgrounds()
    elif a.cmd == "check":
        res = check(a.frames, a.scale, a.only.split(",") if a.only else None)
        if a.json:
            a.json.write_text(json.dumps(res, indent=1))
        print(summarize(res))
    elif a.cmd == "sheet":
        styles = [s["id"] for s in frames_index(a.frames)] if a.style == "all" else a.style.split(",")
        for sid in styles:
            out = a.out if (a.out and len(styles) == 1) else LAB / "sheets" / f"{sid}@{a.scale:g}x.png"
            out.parent.mkdir(parents=True, exist_ok=True)
            sheet(a.frames, sid, a.scale, out, a.bgs.split(",") if a.bgs else SHEET_BGS)
    elif a.cmd == "overview":
        ids = a.styles.split(",") if a.styles else [s["id"] for s in frames_index(a.frames)]
        (LAB / "sheets").mkdir(parents=True, exist_ok=True)
        for n in range(0, len(ids), a.per):
            overview(a.frames, ids[n:n + a.per], a.configs.split(","), a.scale, a.bg,
                     LAB / "sheets" / f"overview-{a.bg}-{n // a.per}@{a.scale:g}x.png")
    elif a.cmd == "compare":
        b, f = json.loads(a.before.read_text()), json.loads(a.after.read_text())
        print(f"{'style':14} {'before':>7} {'after':>7}   (min p10 over faces and backgrounds)")
        for sid in f:
            mn = lambda r: min(min(v[0] for v in c.values()) for c in r.values())  # noqa: E731
            bv = f"{mn(b[sid]):7.2f}" if sid in b else "    new"
            print(f"{sid:14} {bv} {mn(f[sid]):7.2f}")


if __name__ == "__main__":
    sys.exit(main())
