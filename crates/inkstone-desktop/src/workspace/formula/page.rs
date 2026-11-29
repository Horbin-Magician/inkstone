use super::{Formula, assets, model, verify};
use anyhow::{Context, Result, ensure};
use image::{
    GrayImage, RgbImage,
    imageops::{self, FilterType},
};
use ort::{session::Session, value::Tensor};
use pdfium_render::prelude::*;
use std::path::Path;

fn config(scale: f32) -> PdfRenderConfig {
    PdfRenderConfig::new()
        .scale_page_by_factor(scale)
        .set_format(PdfBitmapFormat::BGRA)
        .set_reverse_byte_order(true)
        .render_annotations(false)
}
fn raster(page: &PdfPage, cfg: &PdfRenderConfig) -> Result<RgbImage> {
    let bitmap = page.render_with_config(cfg)?;
    let pixels = bitmap
        .as_raw_bytes()
        .chunks_exact(4)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    RgbImage::from_raw(bitmap.width() as u32, bitmap.height() as u32, pixels)
        .context("PDF 位图无效")
}
fn regions(page: &PdfPage, layout: &mut Session) -> Result<Vec<PdfRect>> {
    let scale = 1280. / page.width().value.max(page.height().value);
    let cfg = config(scale);
    let img = raster(page, &cfg)?;
    let (w, h) = img.dimensions();
    let thumb = imageops::resize(&img, 640, 640, FilterType::Triangle);
    let data = (0..3)
        .flat_map(|channel| thumb.pixels().map(move |p| p[channel] as f32 / 255.))
        .collect::<Vec<_>>();
    let outs = layout.run(ort::inputs![
        Tensor::from_array(([1, 3, 640, 640], data))?,
        Tensor::from_array(([1, 2], vec![1000i64, 1000]))?
    ])?;
    let labels = outs[0].try_extract_tensor::<i64>()?.1;
    let boxes = outs[1].try_extract_tensor::<f32>()?.1;
    let scores = outs[2].try_extract_tensor::<f32>()?.1;
    let mut found: Vec<PdfRect> = Vec::new();
    for ((label, b), score) in labels.iter().zip(boxes.chunks_exact(4)).zip(scores) {
        if *label != 2 || *score < 0.5 {
            continue;
        }
        let x = |v: f32, delta: f32| {
            (v * w as f32 / 1000. + delta * scale)
                .clamp(0., w as f32)
                .round() as i32
        };
        let y = |v: f32, delta: f32| {
            (v * h as f32 / 1000. + delta * scale)
                .clamp(0., h as f32)
                .round() as i32
        };
        let (x0, y0) = page.pixels_to_points(x(b[0], -2.), y(b[1], -2.), &cfg)?;
        let (x1, y1) = page.pixels_to_points(x(b[2], 2.), y(b[3], 2.), &cfg)?;
        let r = PdfRect::new(y0, x0, y1, x1);
        if r.width().value < 4. || r.height().value < 4. {
            continue;
        }
        if !found.iter().any(|o| {
            let overlap =
                (o.right().value.min(r.right().value) - o.left().value.max(r.left().value)).max(0.)
                    * (o.top().value.min(r.top().value) - o.bottom().value.max(r.bottom().value))
                        .max(0.);
            overlap
                > 0.5 * (o.width().value * o.height().value).min(r.width().value * r.height().value)
        }) {
            found.push(r);
        }
    }
    found.sort_by(|a, b| {
        b.top()
            .value
            .total_cmp(&a.top().value)
            .then(a.left().value.total_cmp(&b.left().value))
    });
    Ok(found)
}
fn crop(page: &PdfPage, im: &RgbImage, cfg: &PdfRenderConfig, r: PdfRect) -> Result<RgbImage> {
    let (x, y) = page.points_to_pixels(r.left(), r.top(), cfg)?;
    let (u, v) = page.points_to_pixels(r.right(), r.bottom(), cfg)?;
    let lo = x.min(u).clamp(0, im.width() as i32) as u32;
    let hi = x.max(u).clamp(0, im.width() as i32) as u32;
    let top = y.min(v).clamp(0, im.height() as i32) as u32;
    let bottom = y.max(v).clamp(0, im.height() as i32) as u32;
    ensure!(hi > lo && bottom > top, "公式区域为空");
    Ok(imageops::crop_imm(im, lo, top, hi - lo, bottom - top).to_image())
}
fn equation_number(text: &PdfPageText, rect: PdfRect) -> Result<(PdfRect, Option<String>)> {
    let mut run = String::new();
    let mut start = 0.;
    let chars = match text.chars_inside_rect(rect) {
        Ok(chars) => chars,
        Err(PdfiumError::NoCharsInRect) => return Ok((rect, None)),
        Err(error) => return Err(error.into()),
    };
    for c in chars.iter() {
        let Some(ch) = c.unicode_char() else { continue };
        if ch == '(' {
            run.clear();
            start = c.tight_bounds()?.left().value;
        }
        if ch == '(' || !run.is_empty() {
            run.push(ch);
        }
        if ch == ')' {
            let inner = run.trim_start_matches('(').trim_end_matches(')');
            let digits = inner.trim_end_matches(|c: char| c.is_ascii_lowercase());
            if start > rect.left().value + rect.width().value * 0.72
                && !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && inner.len() - digits.len() <= 1
            {
                return Ok((
                    PdfRect::new(
                        rect.bottom(),
                        rect.left(),
                        rect.top(),
                        PdfPoints::new(start - 1.),
                    ),
                    Some(inner.into()),
                ));
            }
            run.clear();
        }
    }
    Ok((rect, None))
}
pub(crate) fn recognize(
    source: &Path,
    work: &Path,
    check: impl Fn() -> Result<()>,
) -> Result<Vec<Formula>> {
    let models = super::super::app_dir().join("components/formulas/models");
    let mut layout = model::session(&assets::layout(&models, &check)?)?;
    let mut doc = super::super::pdf_preview::open_pdf(source).map_err(anyhow::Error::msg)?;
    let font = doc.fonts_mut().helvetica();
    let mut reader = None;
    let mut records = Vec::new();
    let nonce = tempfile::Builder::new().prefix("M").tempdir_in(work)?;
    let nonce = nonce.path().file_name().unwrap().to_string_lossy();
    for i in 0..doc.pages().len() {
        check()?;
        let mut page = doc.pages().get(i)?;
        let boxes = regions(&page, &mut layout)?;
        if boxes.is_empty() {
            continue;
        }
        if reader.is_none() {
            reader = Some(assets::reader(&models, &check)?);
        }
        let reader = reader.as_mut().unwrap();
        let max_scale = 4096. / page.width().value.max(page.height().value);
        let scale = 3f32.min(max_scale * 0.75);
        let cfg = config(scale);
        let im = raster(&page, &cfg)?;
        let has_redactions = page
            .annotations()
            .iter()
            .any(|a| a.annotation_type() == PdfPageAnnotationType::Redacted);
        let mut placements = Vec::new();
        for rect in boxes {
            check()?;
            let text = page.text()?;
            let (ink, tag) = equation_number(&text, rect)?;
            let native = text.inside_rect(ink);
            let latex = verify::recognize(&native, |factor| {
                let img = if factor == 1. {
                    crop(&page, &im, &cfg, ink)?
                } else {
                    let cfg = config(scale * factor);
                    crop(&page, &raster(&page, &cfg)?, &cfg, ink)?
                };
                let gray = GrayImage::from_fn(img.width(), img.height(), |x, y| {
                    let p = img[(x, y)];
                    image::Luma([
                        ((299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32 + 500) / 1000)
                            as u8,
                    ])
                });
                reader.read(&gray, &check)
            })?;
            if latex.is_empty() || latex.contains("$$") {
                continue;
            }
            let id = records.len() + 1;
            let marker = format!("INK{nonce}F{id}X");
            let image = format!("formula_{id}.png");
            crop(&page, &im, &cfg, rect)?.save(work.join(&image))?;
            if !has_redactions && !native.trim().is_empty() {
                placements.push((rect, marker.clone()));
            }
            records.push(Formula {
                marker,
                image,
                tag,
                page: i as usize + 1,
                latex,
            });
        }
        if !placements.is_empty() {
            page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
            for (rect, marker) in placements {
                for idx in (0..page.objects().len()).rev() {
                    let obj = page.objects().get(idx)?;
                    if matches!(
                        obj.object_type(),
                        PdfPageObjectType::Text | PdfPageObjectType::Path
                    ) && obj.bounds()?.to_rect().is_inside(&rect)
                    {
                        drop(obj);
                        page.objects_mut().remove_object_at_index(idx)?;
                    }
                }
                let size = 9f32
                    .min(rect.height().value * 0.7)
                    .min(rect.width().value / (marker.len() as f32 * 0.72));
                page.objects_mut().create_text_object(
                    rect.left(),
                    PdfPoints::new(rect.top().value - size),
                    marker,
                    font,
                    PdfPoints::new(size),
                )?;
            }
            page.regenerate_content()?;
        }
    }
    if !records.is_empty() {
        doc.save_to_file(&work.join("marked.pdf"))?;
    }
    Ok(records)
}
