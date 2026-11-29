use super::super::xberg;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

const REV: &str = "c6bf493e2f7b0b9a29a5870da9880c14e20ff0a3";
const LAYOUT: &str = "3bf2fb0ee6df87435b7ae47f0f3930ec3dc97ec56fd824acc6d57bc7a6b89ef2";
const WEIGHTS: [(&str, &str); 4] = [
    (
        "image_resizer.onnx",
        "e0b075c39700f64d50400f39c8fc186bbb3b5d84d31864008313f376603aca9d",
    ),
    (
        "encoder.onnx",
        "01bf5dc25539ca0cd5b1bd29296ea495977a6ba5f629dc4178277809d26e5e7d",
    ),
    (
        "decoder.onnx",
        "bd695497bf1b22279b7626f5916c79226e1e244c84355f8da7edfd2d921d0072",
    ),
    (
        "tokenizer.json",
        "1dc27b18d6a518d0d5ff3f4bb7bd98521fe80ad39e5b2a246d4109f1bb9d5019",
    ),
];

fn verified(path: &Path, expected: &str) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()) == expected)
}
fn acquire(path: &Path, url: &str, expected: &str, check: &impl Fn() -> Result<()>) -> Result<()> {
    if verified(path, expected)? {
        return Ok(());
    }
    let parent = path.parent().unwrap();
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    xberg::download_verified(url, expected, &mut file, check)?;
    file.persist(path)?;
    Ok(())
}
pub(crate) fn hub_cache() -> Option<PathBuf> {
    std::env::var_os("HF_HUB_CACHE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HF_HOME").map(|h| PathBuf::from(h).join("hub")))
        .or_else(|| std::env::home_dir().map(|h| h.join(".cache/huggingface/hub")))
}

pub(crate) fn layout_snapshot(cache: &Path) -> PathBuf {
    cache
        .join("models--xberg-io--layout-models/snapshots")
        .join(REV)
}

pub(crate) fn reader_installed(dir: &Path) -> bool {
    WEIGHTS.iter().all(|(name, _)| dir.join(name).is_file())
}

pub(super) fn layout(dir: &Path, check: &impl Fn() -> Result<()>) -> Result<PathBuf> {
    if let Some(cache) = hub_cache() {
        let path = layout_snapshot(&cache).join("rtdetr/model.onnx");
        if verified(&path, LAYOUT)? {
            return Ok(path);
        }
    }
    let _lock = xberg::lock_install(dir, check)?;
    let path = dir.join("rtdetr.onnx");
    acquire(
        &path,
        &format!("https://huggingface.co/xberg-io/layout-models/resolve/{REV}/rtdetr/model.onnx"),
        LAYOUT,
        check,
    )?;
    Ok(path)
}
pub(super) fn reader(dir: &Path, check: &impl Fn() -> Result<()>) -> Result<super::model::Reader> {
    {
        let _lock = xberg::lock_install(dir, check)?;
        for (name, hash) in WEIGHTS {
            check()?;
            acquire(
                &dir.join(name),
                &format!(
                    "https://github.com/RapidAI/RapidLaTeXOCR/releases/download/v0.0.0/{name}"
                ),
                hash,
                check,
            )?;
        }
    }
    super::model::Reader::new(dir)
}
