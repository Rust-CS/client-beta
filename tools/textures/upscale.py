#!/usr/bin/env python3
"""Upscales the game's textures for `gl_hd_textures`, with Real-ESRGAN.

    tools/textures/upscale.py FILE [FILE ...]
    tools/textures/upscale.py --assets ~/.steam/steam/steamapps/common/Half-Life

A file is a map, a model, a sprite, a sky side (gfx/env/*.tga) or
decals.wad; --assets takes every one of them but the maps.

The textures come from the player's own game and stay in their cache
(~/.cache/rustclient/textures/x2 and x4): they are not to be shipped.
Needs Pillow, a release build of the client and realesrgan-ncnn-vulkan.
"""

import argparse
import os
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageChops, ImageFilter

ROOT = Path(__file__).resolve().parents[2]
CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "rustclient"
TOOL = CACHE / "tools/realesrgan/unpacked/realesrgan-ncnn-vulkan"
# Texels of the texture's other side added around it, so that it still tiles.
BORDER = 16


def pad(image, tiles):
    """The texture with BORDER texels around it: its own other side when it
    tiles, else its edges carried on."""
    w, h = image.size
    if not tiles:
        padded = Image.new(image.mode, (w + 2 * BORDER, h + 2 * BORDER))
        xs = ((0, 0, 1, BORDER), (BORDER, 0, w, w), (BORDER + w, w - 1, 1, BORDER))
        ys = ((0, 0, 1, BORDER), (BORDER, 0, h, h), (BORDER + h, h - 1, 1, BORDER))
        for x, left, width, across in xs:
            for y, top, height, down in ys:
                part = image.crop((left, top, left + width, top + height))
                padded.paste(part.resize((across, down), Image.NEAREST), (x, y))
        return padded
    tiled = Image.new(image.mode, (w * 3, h * 3))
    for x in range(3):
        for y in range(3):
            tiled.paste(image, (x * w, y * h))
    return tiled.crop((w - BORDER, h - BORDER, w * 2 + BORDER, h * 2 + BORDER))


def bleed(image):
    """Fills see-through texels with their neighbours' colour, so that the
    model does not draw a fringe of the hole colour."""
    alpha = image.getchannel("A")
    filled = Image.new("RGB", image.size)
    filled.paste(image.convert("RGB"), mask=alpha)
    known = alpha.copy()
    for _ in range(8):
        grown = filled.filter(ImageFilter.MaxFilter(3))
        filled.paste(grown, mask=ImageChops.invert(known))
        known = known.filter(ImageFilter.MaxFilter(3))
    return filled


def keep_colors(large, original):
    """Takes the model's detail but the original's colours: what differs when
    the result is shrunk back is put right."""
    small = large.resize(original.size, Image.LANCZOS)
    up = lambda image: image.resize(large.size, Image.BICUBIC)
    large = ImageChops.add(large, up(ImageChops.subtract(original, small)))
    return ImageChops.subtract(large, up(ImageChops.subtract(small, original)))


def assets(game):
    """Every file under the game directory with textures, maps aside."""
    found = []
    for mod in ("cstrike", "cstrike_hd", "cstrike_addon"):
        root = game / mod
        found += root.glob("models/**/*.mdl")
        found += root.glob("sprites/**/*.spr")
        found += root.glob("gfx/env/*.tga")
        found += root.glob("decals.wad")
    found += (game / "valve").glob("sprites/*.spr")
    found += (game / "valve").glob("gfx/env/*.tga")
    return found


def target(exported):
    """The name the upscaled copy goes by: without the `.c` of a texture
    that does not tile."""
    return exported.name.removesuffix(".c.tga").removesuffix(".tga") + ".tga"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("files", nargs="*")
    parser.add_argument("--assets", type=Path, metavar="GAME_DIR")
    parser.add_argument("--client", default=ROOT / "target/release/rustclient")
    parser.add_argument("--tool", default=TOOL)
    parser.add_argument("--model", default="realesrgan-x4plus")
    parser.add_argument("--gpu", default="0")
    args = parser.parse_args()

    out = {scale: CACHE / f"textures/x{scale}" for scale in (2, 4)}
    for directory in out.values():
        directory.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory() as work:
        work = Path(work)
        exported, padded, raw = work / "exported", work / "padded", work / "raw"
        for directory in (exported, padded, raw):
            directory.mkdir()
        files = args.files + (assets(args.assets) if args.assets else [])
        skipped = []
        for path in files:
            run = subprocess.run(
                [args.client, "--export-textures", exported, path], capture_output=True
            )
            # A model's texture and sequence files are not models themselves.
            if run.returncode:
                skipped.append(path)
        if skipped:
            print(f"{len(skipped)} of {len(files)} files had nothing to export")

        todo = [p for p in sorted(exported.glob("*.tga")) if not (out[4] / target(p)).exists()]
        print(f"{len(todo)} textures to upscale")
        if not todo:
            return
        for path in todo:
            image = Image.open(path).convert("RGBA")
            masked = image.getchannel("A").getextrema()[0] < 255
            rgb = bleed(image) if masked else image.convert("RGB")
            pad(rgb, not path.name.endswith(".c.tga")).save(padded / f"{path.stem}.png")

        tool = Path(args.tool)
        subprocess.run(
            [tool, "-i", padded, "-o", raw, "-n", args.model, "-m", tool.parent / "models",
             "-g", args.gpu, "-f", "png"],
            check=True,
            stderr=subprocess.DEVNULL,
        )

        for path in todo:
            image = Image.open(path).convert("RGBA")
            w, h = image.size
            alpha = image.getchannel("A")
            masked = alpha.getextrema()[0] < 255
            original = bleed(image) if masked else image.convert("RGB")
            large = Image.open(raw / f"{path.stem}.png").convert("RGB")
            large = large.crop((BORDER * 4, BORDER * 4, (BORDER + w) * 4, (BORDER + h) * 4))
            large = keep_colors(large, original)
            for scale in (2, 4):
                size = (w * scale, h * scale)
                result = large.resize(size, Image.LANCZOS).convert("RGBA")
                if masked:
                    cut = alpha.resize(size, Image.BICUBIC).point(lambda a: 255 if a >= 128 else 0)
                    holes = Image.new("RGBA", size, (0, 0, 0, 0))
                    result = Image.composite(result, holes, cut)
                result.save(out[scale] / target(path))


if __name__ == "__main__":
    main()
