# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later
# -*- coding: utf-8 -*-
"""What a member picture must be before it is stored: type by magic bytes, re-encoded without metadata, pixel cap.
Shared by the site image upload (controllers/owner_site.py) and the blog post thumbnail (controllers/main.py)."""
import io

from PIL import Image, ImageOps, UnidentifiedImageError, WebPImagePlugin

# odoo.tools.image turns off Pillow's lazy plugin loading, so WebP is unknown unless its plugin is imported.
WEBP_READER = WebPImagePlugin.WebPImageFile
MAX_IMAGE_BYTES = 2 * 1024 * 1024
MAX_IMAGE_PIXELS = 16_000_000
IMAGE_MAGIC = (
    (b"\xff\xd8\xff", "image/jpeg"),
    (b"\x89PNG\r\n\x1a\n", "image/png"),
    (b"GIF87a", "image/gif"),
    (b"GIF89a", "image/gif"),
)


def _image_mimetype(data):
    # [@ANCHOR: user_websites:owner_image_mimetype]
    # Verified by [@ANCHOR: test_owner_image_upload_rules]
    for magic, mimetype in IMAGE_MAGIC:
        if data.startswith(magic):
            return mimetype
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp"
    return None


def clean_member_image(data, mimetype):
    # [@ANCHOR: user_websites:owner_image_reencode]
    # Verified by [@ANCHOR: test_owner_image_reencode]
    """Bytes of the picture without its metadata, or None when it cannot be read or is too many pixels.

    A phone photo carries the GPS position of the place it was taken, often a member's home, and the
    image is served publicly. JPEG, PNG and WebP are decoded and written out again, which drops EXIF,
    comments and anything appended after the picture. GIF has no location metadata and is kept as sent,
    but its declared size is checked against the same pixel cap.
    """
    if mimetype == "image/gif":
        try:
            width, height = Image.open(io.BytesIO(data), formats=["GIF"]).size
        except (UnidentifiedImageError, OSError, ValueError, SyntaxError, Image.DecompressionBombError):
            return None
        return data if width * height <= MAX_IMAGE_PIXELS else None
    try:
        picture = Image.open(io.BytesIO(data), formats=["JPEG", "PNG", "WEBP"])
        width, height = picture.size
        if width * height > MAX_IMAGE_PIXELS:
            return None
        picture = ImageOps.exif_transpose(picture)
        picture.load()
        out = io.BytesIO()
        if mimetype == "image/jpeg":
            picture.convert("RGB").save(out, "JPEG", quality=90)
        elif mimetype == "image/png":
            picture.save(out, "PNG")
        else:
            picture.save(out, "WEBP", quality=90)
    except (UnidentifiedImageError, OSError, ValueError, SyntaxError, Image.DecompressionBombError):
        return None
    return out.getvalue()
