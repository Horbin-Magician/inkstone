//! Native CPU inference for the pinned RapidLaTeXOCR resizer, encoder and autoregressive decoder.
//! Preprocessing and token decoding follow RapidAI/RapidLaTeXOCR (MIT).
use anyhow::{Context, Result, ensure};
use image::{
    GrayImage, Luma,
    imageops::{self, FilterType},
};
use ort::{session::Session, value::Tensor};
use std::path::Path;

pub(super) fn session(path: &Path) -> Result<Session> {
    Ok(Session::builder()?
        .with_intra_threads(2)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_file(path)?)
}

/// Normalize contrast and polarity, then align the tight ink bounds to the model stride.
fn pad(im: &GrayImage) -> Option<GrayImage> {
    let lo = *im.as_raw().iter().min()?;
    let hi = *im.as_raw().iter().max()?;
    if hi == lo {
        return None;
    }
    let range = (hi - lo) as u32;
    let mean = im.as_raw().iter().map(|&p| u64::from(p - lo)).sum::<u64>() as f64
        / im.as_raw().len() as f64;
    let invert = mean * 255. <= 128. * range as f64;
    let norm = |v: u8| {
        let v = u32::from(v - lo) * 255 / range;
        (if invert { 255 - v } else { v }) as u8
    };
    let (mut x0, mut y0, mut x1, mut y1) = (im.width(), im.height(), 0, 0);
    for (x, y, p) in im.enumerate_pixels() {
        if norm(p[0]) < 128 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(GrayImage::from_fn(
        (x1 - x0).next_multiple_of(32),
        (y1 - y0).next_multiple_of(32),
        |x, y| {
            Luma([if x + x0 < x1 && y + y0 < y1 {
                norm(im[(x + x0, y + y0)][0])
            } else {
                255
            }])
        },
    ))
}

fn fit(mut im: GrayImage) -> GrayImage {
    let ratio = (im.width() as f64 / 672.).max(im.height() as f64 / 192.);
    if ratio > 1. {
        im = imageops::resize(
            &im,
            ((im.width() as f64 / ratio) as u32).max(1),
            ((im.height() as f64 / ratio) as u32).max(1),
            FilterType::Triangle,
        );
    }
    if im.width() < 32 || im.height() < 32 {
        let mut out = GrayImage::from_pixel(im.width().max(32), im.height().max(32), Luma([255]));
        imageops::replace(&mut out, &im, 0, 0);
        im = out;
    }
    im
}

fn pixels(im: &GrayImage) -> Result<Tensor<f32>> {
    let data = im
        .as_raw()
        .iter()
        .map(|&v| (f32::from(v) - 0.7931 * 255.) * (1. / (0.1738 * 255.)))
        .collect::<Vec<_>>();
    Ok(Tensor::from_array((
        [1, 1, im.height() as usize, im.width() as usize],
        data,
    ))?)
}
fn argmax(logits: &[f32]) -> Result<usize> {
    logits
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(i, _)| i)
        .context("模型输出为空")
}

pub(super) struct Reader {
    resize: Session,
    encoder: Session,
    decoder: Session,
    vocab: Vec<String>,
}
impl Reader {
    pub fn new(dir: &Path) -> Result<Self> {
        let data: serde_json::Value =
            serde_json::from_reader(std::fs::File::open(dir.join("tokenizer.json"))?)?;
        let entries = data["model"]["vocab"].as_object().context("缺少公式词表")?;
        let mut vocab = vec![String::new(); entries.len()];
        for (token, id) in entries {
            let idx = id.as_u64().context("无效词表")? as usize;
            *vocab.get_mut(idx).context("无效词号")? = token.replace('Ġ', " ");
        }
        Ok(Self {
            resize: session(&dir.join("image_resizer.onnx"))?,
            encoder: session(&dir.join("encoder.onnx"))?,
            decoder: session(&dir.join("decoder.onnx"))?,
            vocab,
        })
    }
    pub fn read(&mut self, image: &GrayImage, check: &impl Fn() -> Result<()>) -> Result<String> {
        let Some(input) = pad(image).map(fit) else {
            return Ok(String::new());
        };
        let (mut w, mut h) = input.dimensions();
        let mut filter = FilterType::Lanczos3;
        let mut attempts = 0;
        let encoder_input = loop {
            attempts += 1;
            check()?;
            let resized;
            let image = if input.dimensions() == (w, h) {
                &input
            } else {
                resized = fit(imageops::resize(&input, w, h, filter));
                &resized
            };
            let Some(im) = pad(image) else {
                return Ok(String::new());
            };
            let tensor = pixels(&im)?;
            let out = self.resize.run(ort::inputs![&tensor])?;
            let (_, logits) = out[0].try_extract_tensor::<f32>()?;
            w = (argmax(logits)? as u32 + 1) * 32;
            if w == im.width() || attempts == 10 {
                break tensor;
            }
            let r = w as f64 / im.width() as f64;
            h = ((h as f64 * r) as u32).clamp(1, 2048);
            filter = if r > 1. {
                FilterType::Triangle
            } else {
                FilterType::Lanczos3
            };
        };
        // The reference uses near-zero temperature. Select the maximum logit directly.
        let context = self.encoder.run(ort::inputs![encoder_input])?;
        let mut ids = vec![1i64];
        let mut result = String::new();
        for _ in 0..512 {
            check()?;
            let shape = [1, ids.len()];
            let out = self.decoder.run(ort::inputs![
                Tensor::from_array((shape, ids.clone()))?,
                Tensor::from_array((shape, vec![true; ids.len()]))?,
                &context[0]
            ])?;
            let (dims, scores) = out[0].try_extract_tensor::<f32>()?;
            let width = *dims.last().context("缺少解码维度")? as usize;
            ensure!(width > 0 && scores.len() >= width, "无效解码输出");
            let token = argmax(&scores[scores.len() - width..])?;
            if token == 2 {
                break;
            }
            ids.push(token as i64);
            if token > 2 {
                result.push_str(self.vocab.get(token).context("未知公式词号")?);
            }
        }
        Ok(clean(&result))
    }
}

fn clean(raw: &str) -> String {
    use std::sync::LazyLock;
    static NAME: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?:\\operatorname|\\mathrm|\\text|\\mathbf)\s?\*? \{.*?\}").unwrap()
    });
    let raw = NAME.replace_all(raw, |m: &regex::Captures| m[0].replace(' ', ""));
    let mut result = String::new();
    let mut chars = raw.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != ' ' {
            result.push(ch);
            continue;
        }
        let last = result.chars().next_back();
        if last == Some('\\')
            || (last.is_some_and(|c| c.is_ascii_alphabetic())
                && chars.peek().is_some_and(char::is_ascii_alphabetic))
        {
            result.push(' ');
        }
    }
    result
}
