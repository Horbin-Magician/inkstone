"""Find display equations and prepare a disposable, anchored PDF for Xberg."""
import hashlib
import json
import re
import secrets
import sys
from collections import Counter
from difflib import SequenceMatcher
from pathlib import Path

import numpy as np
import onnxruntime as ort
import pymupdf
import requests
from filelock import FileLock
from huggingface_hub import hf_hub_download, try_to_load_from_cache
from PIL import Image
from rapid_latex_ocr import LaTeXOCR

WEIGHTS = {
    "image_resizer.onnx": "e0b075c39700f64d50400f39c8fc186bbb3b5d84d31864008313f376603aca9d",
    "encoder.onnx": "01bf5dc25539ca0cd5b1bd29296ea495977a6ba5f629dc4178277809d26e5e7d",
    "decoder.onnx": "bd695497bf1b22279b7626f5916c79226e1e244c84355f8da7edfd2d921d0072",
    "tokenizer.json": "1dc27b18d6a518d0d5ff3f4bb7bd98521fe80ad39e5b2a246d4109f1bb9d5019",
}


def recognizer(cache):
    cache.mkdir(parents=True, exist_ok=True)
    with FileLock(str(cache / "download.lock")):
        for name, digest in WEIGHTS.items():
            dest = cache / name
            if dest.is_file():
                with dest.open("rb") as stream:
                    if hashlib.file_digest(stream, "sha256").hexdigest() == digest:
                        continue
            url = "https://github.com/RapidAI/RapidLaTeXOCR/releases/download/v0.0.0/" + name
            with requests.get(url, stream=True, timeout=(15, 90)) as response:
                response.raise_for_status()
                tmp = cache / (name + ".part")
                with tmp.open("wb") as output:
                    checksum = hashlib.sha256()
                    for chunk in response.iter_content(256 * 1024):
                        output.write(chunk)
                        checksum.update(chunk)
            if checksum.hexdigest() != digest:
                tmp.unlink()
                raise ValueError("公式模型校验失败：" + name)
            tmp.replace(dest)
    return LaTeXOCR(image_resizer_path=cache / "image_resizer.onnx",
                    encoder_path=cache / "encoder.onnx", decoder_path=cache / "decoder.onnx",
                    tokenizer_json=cache / "tokenizer.json")


def render(page, rect, scale):
    pix = page.get_pixmap(matrix=pymupdf.Matrix(scale, scale), clip=rect,
                          colorspace=pymupdf.csRGB, alpha=False, annots=False)
    return Image.frombytes("RGB", (pix.width, pix.height), pix.samples)


def regions(page, session):
    bounds = page.rect
    scale = 1280 / max(bounds.width, bounds.height)
    thumbnail = render(page, bounds, scale).resize((640, 640), Image.Resampling.BILINEAR)
    pixels = np.asarray(thumbnail, dtype=np.float32).transpose(2, 0, 1)[None] / 255
    labels, boxes, scores = session.run(None, {"images": pixels, "orig_target_sizes":
        np.array([[1000, 1000]], dtype=np.int64)})
    found = []
    for label, box, score in zip(labels[0], boxes[0], scores[0]):
        if label != 2 or score < 0.5:
            continue
        x0, y0, x1, y1 = box
        rect = pymupdf.Rect(x0 * bounds.width / 1000, y0 * bounds.height / 1000,
                            x1 * bounds.width / 1000, y1 * bounds.height / 1000)
        rect = (rect + (-2, -2, 2, 2)) & bounds
        if rect.width < 4 or rect.height < 4:
            continue
        if any((rect & other).get_area() > .5 * min(rect.get_area(), other.get_area()) for other in found):
            continue
        found.append(rect)
    return sorted(found, key=lambda r: (r.y0, r.x0))


def restore_operators(formula, source_text):
    # OCR sometimes spells an upright operator as a product of italic letters.
    # Require a matching operator call in the PDF text at this formula's position.
    for name in ("exp", "log", "ln", "sin", "cos", "tan", "sinh", "cosh", "tanh"):
        if re.search(r"(?<![a-zA-Z])" + name + r"\s*\(", source_text):
            spelling = r"(?<![a-zA-Z\\])" + r"\s+".join(name) + r"(?=\s*\()"
            formula = re.sub(spelling, lambda _: "\\" + name, formula)
    return formula


# Use visible letters, numbers and commas as evidence. PDF text order alone
# cannot reconstruct fractions, delimiters, superscripts or integral limits.
def symbol_sequence(text):
    return "".join(c for c in text if c.isalpha() or c.isdecimal() or c in ",′")


GREEK = dict(zip(
    "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega".split(),
    "αβγδεζηθικλμνξοπρστυφχψω", strict=True,
))
GLYPHS = {**GREEK, **{name.capitalize(): char.upper() for name, char in GREEK.items()},
          "varsigma": "ς", "varepsilon": "ε", "varphi": "φ", "vartheta": "ϑ",
          "varpi": "ϖ", "varrho": "ϱ", "prime": "′"}


def without_spacing(latex):
    tokens = re.findall(r"\\[A-Za-z]+|\\.|[^\s]", latex)
    return [t for t in tokens if t not in (r"\,", r"\!", r"\;", r"\:", "\\ ")]


def latex_symbols(formula):
    text = re.sub(r"\\([A-Za-z]+)", lambda m: GLYPHS.get(m[1], ""), formula)
    text = re.sub(r"\\[,!;: ]", "", text)
    return symbol_sequence(text.replace("'", "′"))


def supported_change(before, after, source):
    # Every changed symbol needs support in context, including the neighbors
    # joined by a deletion. Missing glyphs in the PDF are common.
    if before == after or not after:
        return False
    original = Counter(before)
    revised = Counter(after)
    native = Counter(source)
    for c in original.keys() | revised.keys():
        if abs(revised[c] - native[c]) > abs(original[c] - native[c]):
            return False
    for operation, _, _, start, end in SequenceMatcher(None, before, after, autojunk=False).get_opcodes():
        if operation != "equal":
            left = after[max(0, start - 2):end]
            right = after[start:end + 2]
            contexts = [left, right] if start < end else [left + right]
            if not any(len(fragment) >= 3 and fragment in source for fragment in contexts):
                return False
    return True


def recognize_formula(engine, page, ink, scale):
    source_text = page.get_textbox(ink)
    source = symbol_sequence(source_text)

    def read(at_scale):
        latex, _ = engine(np.array(render(page, ink, at_scale)))
        return restore_operators(latex.strip(), source_text)

    first = read(scale)
    before = latex_symbols(first)
    native = Counter(source)
    observed = Counter(before)
    if (len(source) < 4 or not observed - native
            or (observed & native).total() < .6 * len(before)):
        return first
    # Only replace the complete LaTeX tree when two independent resolutions
    # agree on it (including scripts and fractions) and the text confirms the edit.
    second = read(scale * 4 / 3)
    if not supported_change(before, latex_symbols(second), source):
        return first
    third = read(scale * 5 / 6)
    return second if without_spacing(second) == without_spacing(third) else first


def recognize(source, work, cache):
    repo = "xberg-io/layout-models"
    file = "rtdetr/model.onnx"
    revision = "c6bf493e2f7b0b9a29a5870da9880c14e20ff0a3"
    layout = try_to_load_from_cache(repo, file, revision=revision)
    if not isinstance(layout, str):
        layout = hf_hub_download(repo, file, revision=revision)
    session = ort.InferenceSession(layout, providers=["CPUExecutionProvider"])
    records = []
    engine = None
    nonce = secrets.token_hex(4)
    with pymupdf.open(source) as doc:
        for page in doc:
            # MuPDF text and redaction coordinates are unrotated. Normalize the working copy.
            if page.rotation:
                page.remove_rotation()
            boxes = regions(page, session)
            words = page.get_text("words") if boxes else []
            placements = []
            has_redactions = any(a.type[0] == pymupdf.PDF_ANNOT_REDACT for a in page.annots())
            for rect in boxes:
                if engine is None:
                    engine = recognizer(cache)
                ink = pymupdf.Rect(rect)
                number = None
                for word in words:
                    w = pymupdf.Rect(word[:4])
                    match = re.fullmatch(r"\((\d+[a-z]?)\)", word[4])
                    if match and w.x0 > rect.x0 + .72 * rect.width and rect.contains((w.tl + w.br) / 2):
                        number = match.group(1)
                        ink.x1 = w.x0 - 1
                        break
                scale = min(3, 1900 / max(rect.width, rect.height))
                formula = recognize_formula(engine, page, ink, scale)
                if not formula or "$$" in formula:
                    continue
                index = len(records) + 1
                marker = f"INKM{nonce}F{index}X"
                image = f"formula_{index}.png"
                render(page, rect, scale).save(work / image)
                records.append(dict(marker=marker, latex=formula, tag=number,
                                    page=page.number + 1, image=image))
                # Scans need the full original image for text OCR. Keep those
                # pages intact and supply source-linked equations in the appendix.
                if words and not has_redactions and page.get_textbox(rect).strip():
                    placements.append((rect, marker))
            if placements:
                for rect, _ in placements:
                    page.add_redact_annot(rect, fill=(1, 1, 1))
                page.apply_redactions(images=0, graphics=1)
                for rect, marker in placements:
                    size = min(9, .7 * rect.height,
                               .95 * rect.width / pymupdf.get_text_length(marker, fontsize=1))
                    page.insert_text((rect.x0, rect.y0 + size), marker, fontsize=size)
        if records:
            doc.save(work / "marked.pdf", garbage=1, deflate=True)
    (work / "formulas.json").write_text(json.dumps(records, ensure_ascii=False), encoding="utf-8")


if __name__ == "__main__":
    recognize(*map(Path, sys.argv[1:]))
