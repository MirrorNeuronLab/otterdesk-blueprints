"""OCR format policy and immutable input preparation for a recursive batch."""

import io
from pathlib import Path

import pypdfium2 as pdfium
from PIL import Image, UnidentifiedImageError

from mn_folder_files_skill import ScanLimits, capture_folder
from mn_nvidia_ocr_skill import detect_document_suffix
from mn_nvidia_ocr_skill.contracts import (
    MAX_INPUT_BYTES,
    MAX_PAGES,
    MAX_PIXELS,
    SUFFIXES,
)
from mn_nvidia_ocr_skill.office import OFFICE_SUFFIXES, render_office_pdf
from mn_sdk.blueprint.hooks import fingerprint
from mn_sdk.blueprint.outputs import materialize_file


class DocumentInputError(ValueError):
    """A source cannot be prepared; safe to report without document contents."""


def snapshot_folder(block, folder):
    return capture_folder(
        block,
        folder,
        suffixes=SUFFIXES | OFFICE_SUFFIXES,
        limits=ScanLimits(max_file_bytes=MAX_INPUT_BYTES),
    )


def validate_document(data, suffix):
    """Reject corrupt/oversized pages before starting any GPU work."""
    try:
        if suffix == ".pdf":
            with pdfium.PdfDocument(data) as document:
                if not 0 < len(document) <= MAX_PAGES:
                    raise DocumentInputError("PDF must contain between 1 and 50 pages")
        else:
            with Image.open(io.BytesIO(data)) as image:
                if getattr(image, "n_frames", 1) != 1:
                    raise DocumentInputError(
                        "Multi-frame images are unsupported; use a PDF"
                    )
                if not 0 < image.width * image.height <= MAX_PIXELS:
                    raise DocumentInputError("Image exceeds 25 million pixels")
                image.load()
    except DocumentInputError:
        raise
    except (
        pdfium.PdfiumError,
        UnidentifiedImageError,
        OSError,
        ValueError,
        Image.DecompressionBombError,
    ):
        raise DocumentInputError(
            "Document is corrupt, encrypted or unsupported"
        ) from None


def prepare_document(block, item):
    suffix = Path(item["source"]).suffix.lower()
    source = materialize_file(
        block,
        item["file"],
        path=block.root + "/inputs/" + fingerprint(item["source"]) + suffix,
    )
    if suffix in OFFICE_SUFFIXES:
        data = render_office_pdf(source, check=block.check, max_bytes=MAX_INPUT_BYTES)
        suffix = ".pdf"
        ref = block.store.commit_bytes(
            block.root + "/rendered/" + fingerprint(item["source"]) + ".pdf",
            data,
            kind="ocr_rendered_pdf",
        ).to_dict()
        ocr_hash = ref["sha256"]
    else:
        data = source.read_bytes()
        try:
            suffix = detect_document_suffix(data)
        except ValueError:
            raise DocumentInputError(
                "Document signature is invalid or unsupported"
            ) from None
        ref, ocr_hash = item["file"], item["source_sha256"]
    validate_document(data, suffix)
    return {"document": ref, "suffix": suffix, "input_sha256": ocr_hash}
