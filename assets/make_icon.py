"""Draws the cl-audio mascot (with headset): the app icon (AppIcon.icns) and the menu bar icons.

Usage: python3 assets/make_icon.py
Writes icon-1024.png, AppIcon.icns, and tray-idle.rgba / tray-recording.rgba (raw 40x40 RGBA, drawn at 20 pt).
"""

import math
import pathlib
import shutil
import subprocess
import tempfile

from PIL import Image, ImageDraw

HERE = pathlib.Path(__file__).parent
SCALE = 4  # drawn at 4096 px and scaled down, for smooth edges
PURPLE = "#5B5FC7"
PURPLE_DARK = "#4A4DAE"
ORANGE = "#D97757"
INK = "#1F1F2E"
WHITE = "#FFFFFF"
CUSHION = "#DADCF5"
# Menu bar: white would vanish on a light bar, so the headset is a purple readable on light and dark.
TRAY_HEADSET = "#7B83EB"
TRAY_CUSHION = "#B4B8F5"
RED = "#FF3B30"
TRAY_PX = 40


def s(*values):
    return [v * SCALE for v in values]


def draw_icon() -> Image.Image:
    img = Image.new("RGBA", (1024 * SCALE, 1024 * SCALE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    # macOS icon grid: 824 px tile with continuous-looking corners.
    d.rounded_rectangle(s(100, 100, 924, 924), radius=185 * SCALE, fill=PURPLE)
    d.ellipse(s(318, 772, 706, 812), fill=PURPLE_DARK)
    draw_mascot(d, headset=WHITE, cushion=CUSHION)
    return img.resize((1024, 1024), Image.Resampling.LANCZOS)


def draw_tray(recording: bool) -> Image.Image:
    img = Image.new("RGBA", (1024 * SCALE, 1024 * SCALE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    draw_mascot(d, headset=TRAY_HEADSET, cushion=TRAY_CUSHION)
    if recording:
        d.ellipse(s(700, 230, 860, 390), fill=RED)
    # Square crop around the mascot (and the red dot).
    return img.crop(s(200, 230, 860, 890)).resize((TRAY_PX, TRAY_PX), Image.Resampling.LANCZOS)


def draw_mascot(d: ImageDraw.ImageDraw, headset: str, cushion: str) -> None:
    # Mascot: body, arms, legs, eyes.
    d.rectangle(s(312, 420, 712, 712), fill=ORANGE)
    d.rectangle(s(262, 540, 312, 612), fill=ORANGE)
    d.rectangle(s(712, 540, 762, 612), fill=ORANGE)
    for x in (352, 432, 552, 632):
        d.rectangle(s(x, 712, x + 40, 790), fill=ORANGE)
    d.rectangle(s(408, 500, 448, 572), fill=INK)
    d.rectangle(s(576, 500, 616, 572), fill=INK)

    # Headband: thick arc with rounded ends, resting on the ear cups.
    cx, cy, r, width = 512, 560, 268, 46
    d.arc(s(cx - r, cy - r, cx + r, cy + r), start=180, end=360, fill=headset, width=width * SCALE)
    for angle in (180, 360):
        ex = cx + (r - width / 2) * math.cos(math.radians(angle))
        ey = cy + (r - width / 2) * math.sin(math.radians(angle))
        d.ellipse(s(ex - width / 2, ey - width / 2, ex + width / 2, ey + width / 2), fill=headset)

    # Ear cups with a soft cushion towards the head.
    d.rounded_rectangle(s(214, 468, 300, 652), radius=40 * SCALE, fill=headset)
    d.rounded_rectangle(s(724, 468, 810, 652), radius=40 * SCALE, fill=headset)
    d.rounded_rectangle(s(284, 486, 322, 634), radius=16 * SCALE, fill=cushion)
    d.rounded_rectangle(s(702, 486, 740, 634), radius=16 * SCALE, fill=cushion)

    # Microphone boom from the left cup towards the mouth.
    points = []
    p0, p1, p2 = (250, 640), (262, 700), (400, 676)
    for i in range(41):
        t = i / 40
        x = (1 - t) ** 2 * p0[0] + 2 * (1 - t) * t * p1[0] + t**2 * p2[0]
        y = (1 - t) ** 2 * p0[1] + 2 * (1 - t) * t * p1[1] + t**2 * p2[1]
        points.append((x * SCALE, y * SCALE))
    d.line(points, fill=headset, width=20 * SCALE, joint="curve")
    d.ellipse(s(384, 650, 440, 702), fill=headset)
    d.ellipse(s(396, 662, 428, 690), fill=INK)


def build_icns(icon: Image.Image) -> None:
    with tempfile.TemporaryDirectory() as tmp:
        iconset = pathlib.Path(tmp) / "AppIcon.iconset"
        iconset.mkdir()
        for size in (16, 32, 128, 256, 512):
            icon.resize((size, size), Image.Resampling.LANCZOS).save(iconset / f"icon_{size}x{size}.png")
            icon.resize((size * 2, size * 2), Image.Resampling.LANCZOS).save(iconset / f"icon_{size}x{size}@2x.png")
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(HERE / "AppIcon.icns")], check=True)


if __name__ == "__main__":
    icon = draw_icon()
    icon.save(HERE / "icon-1024.png")
    if shutil.which("iconutil"):
        build_icns(icon)
    for name, recording in (("tray-idle", False), ("tray-recording", True)):
        tray = draw_tray(recording)
        tray.save(HERE / f"{name}.png")
        (HERE / f"{name}.rgba").write_bytes(tray.tobytes())
