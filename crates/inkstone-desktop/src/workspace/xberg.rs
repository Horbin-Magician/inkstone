//! The pinned CLI lives outside the vault and the application bundle.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub(super) const VERSION: &str = "1.5.4";
const MAC: &str = "xberg-cli-aarch64-apple-darwin";
const WINDOWS: &str = "xberg-cli-x86_64-pc-windows-msvc";

#[derive(Clone, Copy)]
enum Binary {
    Xberg,
    Uv,
}

fn release(binary: Binary) -> Result<(&'static str, &'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH, binary) {
        ("macos", "aarch64", Binary::Xberg) => Ok((
            MAC,
            "tar.gz",
            "f140fc79970e94dab5c483e3df1540128e9e03419787722586a5329ab38f8a5c",
        )),
        ("windows", "x86_64", Binary::Xberg) => Ok((
            WINDOWS,
            "zip",
            "916d7178eaad177da6da8895331763beababff986b86eaf66ff1312aba5c5131",
        )),
        ("macos", "aarch64", Binary::Uv) => Ok((
            "uv-aarch64-apple-darwin",
            "tar.gz",
            "e419bf07533bdbf48795fc793601c834dd79db57a8c49ce8e25cfe3a8639958d",
        )),
        ("windows", "x86_64", Binary::Uv) => Ok((
            "uv-x86_64-pc-windows-msvc",
            "zip",
            "297b3881fe1adfb922becc2c1613202abb41dc83ea5ff43d472aa087ca1f8683",
        )),
        _ => anyhow::bail!("当前平台暂无 Xberg 组件"),
    }
}

fn component_dir() -> PathBuf {
    super::app_dir().join("components").join("xberg")
}

fn executable(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) { "xberg.exe" } else { "xberg" })
}

pub(super) fn installed() -> bool {
    executable(&component_dir().join(VERSION)).is_file()
}

pub(super) fn install(check: impl Fn() -> Result<()>) -> Result<()> {
    install_binary(Binary::Xberg, check).map(|_| ())
}

pub(super) fn install_uv(check: impl Fn() -> Result<()>) -> Result<PathBuf> {
    install_binary(Binary::Uv, check)
}

pub(super) fn lock_install(root: &Path, check: impl Fn() -> Result<()>) -> Result<fs::File> {
    fs::create_dir_all(root)?;
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("install.lock"))?;
    loop {
        check()?;
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    Ok(lock)
}

fn install_binary(binary: Binary, check: impl Fn() -> Result<()>) -> Result<PathBuf> {
    let (name, version, repo, tag_prefix) = match binary {
        Binary::Uv => ("uv", "0.13.10", "astral-sh/uv", ""),
        Binary::Xberg => ("xberg", VERSION, "xberg-io/xberg", "v"),
    };
    let root = super::app_dir().join("components").join(name);
    let filename = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let target = root.join(version).join(&filename);
    if target.is_file() {
        return Ok(target);
    }
    let (folder, extension, expected) = release(binary)?;
    let _lock = lock_install(&root, &check)?;
    if target.is_file() {
        return Ok(target);
    }
    let temp = tempfile::tempdir_in(&root)?;
    let archive = temp.path().join(format!("engine.{extension}"));
    let url = format!(
        "https://github.com/{repo}/releases/download/{tag_prefix}{version}/{folder}.{extension}"
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()?;
    let mut response = client.get(url).send()?.error_for_status()?;
    let mut file = fs::File::create(&archive)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        check()?;
        let count = response.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        file.write_all(&buffer[..count])?;
        hash.update(&buffer[..count]);
    }
    drop(file);
    ensure!(
        format!("{:x}", hash.finalize()) == expected,
        "组件下载校验失败，请重试"
    );
    // Both supported operating systems ship bsdtar with ZIP and gzip support.
    #[cfg(windows)]
    let tar = PathBuf::from(std::env::var_os("SystemRoot").context("缺少系统路径")?)
        .join("System32/tar.exe");
    #[cfg(not(windows))]
    let tar = PathBuf::from("/usr/bin/tar");
    let mut unpack = Command::new(tar);
    let unpacked = temp.path().join("unpacked");
    fs::create_dir(&unpacked)?;
    unpack.arg("-xf").arg(archive).arg("-C").arg(&unpacked);
    run(unpack, temp.path(), &check)?;
    let nested = unpacked.join(folder);
    let payload = if nested.join(&filename).is_file() {
        nested
    } else {
        unpacked
    };
    let mut probe = Command::new(payload.join(filename));
    probe.arg("--version");
    run(probe, temp.path(), &check).context("无法运行下载的组件")?;
    check()?;
    fs::rename(payload, root.join(version))?;
    Ok(target)
}

pub(super) fn run(mut command: Command, dir: &Path, check: impl Fn() -> Result<()>) -> Result<()> {
    let log = dir.join("stderr.log");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log)?)
        .spawn()?;
    loop {
        if let Err(error) = check() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let diagnostic = fs::read_to_string(log).unwrap_or_default();
                anyhow::bail!(
                    "组件运行失败（{status}） {}",
                    diagnostic
                        .lines()
                        .rev()
                        .take(3)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join(" ")
                );
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub(super) fn extract(
    path: &Path,
    layout: bool,
    tables: bool,
    ocr: bool,
    figures: &Path,
    check: impl Fn() -> Result<()>,
) -> Result<String> {
    let dir = tempfile::tempdir()?;
    let output = dir.path().join("note.md");
    let mut command = Command::new(executable(&component_dir().join(VERSION)));
    command
        .args([
            "extract",
            "--no-config-discovery",
            "--no-cache",
            "true",
            "--content-format",
            "markdown",
            "--output",
        ])
        .arg(&output)
        .args([
            "--extract-images",
            "true",
            "--pdf-extract-images",
            "true",
            "--output-dir",
        ])
        .arg(figures);
    if layout || tables {
        command.args([
            "--layout",
            "true",
            "--use-layout-for-markdown",
            "--layout-table-model",
            if tables { "tatr" } else { "disabled" },
        ]);
    }
    if ocr {
        command.args(["--config-json", r#"{"ocr":{"backend":"paddle-ocr","language":"ch","paddle_ocr_settings":{"model_version":"pp-ocrv6","model_tier":"small"}}}"#, "--ocr-scanned-pages"]);
    } else {
        command.args(["--ocr", "false"]);
    }
    command.arg(path);
    run(command, dir.path(), check)?;
    let markdown = fs::read_to_string(output)?;
    ensure!(
        !markdown.trim().is_empty(),
        "未提取到正文，请检查 PDF 或启用中文扫描识别"
    );
    Ok(markdown)
}
