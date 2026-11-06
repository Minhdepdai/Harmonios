#!/usr/bin/env python3
"""Convert one downloaded application icon to a bounded WebP for the DSH cache."""

import argparse
import os
import sys
from pathlib import Path

from PIL import Image, ImageOps

MAX_PIXELS = 16_000_000
MAX_EDGE = 144


def convert(source: Path, destination: Path) -> None:
    Image.MAX_IMAGE_PIXELS = MAX_PIXELS
    with Image.open(source) as opened:
        opened.load()
        image = ImageOps.exif_transpose(opened).convert("RGBA")
        if image.width < 1 or image.height < 1:
            raise ValueError("icon has no pixels")
        if image.width * image.height > MAX_PIXELS:
            raise ValueError("icon dimensions exceed the safety limit")
        image.thumbnail((MAX_EDGE, MAX_EDGE), Image.Resampling.LANCZOS)
        destination.parent.mkdir(parents=True, exist_ok=True)
        image.save(destination, format="WEBP", quality=88, method=6, exact=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    try:
        convert(args.source, args.destination)
    except Exception as error:
        print(f"icon conversion failed: {error}", file=sys.stderr)
        try:
            args.destination.unlink(missing_ok=True)
        except OSError:
            pass
        return 1
    if not args.destination.is_file() or args.destination.stat().st_size < 16:
        print("icon conversion failed: empty WebP output", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
