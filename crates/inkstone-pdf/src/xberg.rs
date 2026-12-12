//! The pinned CLI lives outside the vault and the application bundle.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub const VERSION: &str = "1.5.4";
const MAC: &str = "xberg-cli-aarch64-apple-darwin";
const WINDOWS: &str = "xberg-cli-x86_64-pc-windows-msvc";

fn release() -> Result<(&'static str, &'static str, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok((
            MAC,
            "tar.gz",
            "f140fc79970e94dab5c483e3df1540128e9e03419787722586a5329ab38f8a5c",
        )),
        ("windows", "x86_64") => Ok((
            WINDOWS,
            "zip",
            "916d7178eaad177da6da8895331763beababff986b86eaf66ff1312aba5c5131",
        )),
        _ => anyhow::bail!("当前平台暂无 Xberg 组件"),
    }
}

fn executable(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) { "xberg.exe" } else { "xberg" })
}

pub fn installed(components: &Path) -> bool {
    executable(&components.join("xberg").join(VERSION)).is_file()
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

pub fn install(components: &Path, check: impl Fn() -> Result<()>) -> Result<()> {
    let root = components.join("xberg");
    if installed(components) {
        return Ok(());
    }
    let (folder, extension, expected) = release()?;
    let _lock = lock_install(&root, &check)?;
    if installed(components) {
        return Ok(());
    }
    let temp = tempfile::tempdir_in(&root)?;
    let archive = temp.path().join(format!("engine.{extension}"));
    let url = format!(
        "https://github.com/xberg-io/xberg/releases/download/v{VERSION}/{folder}.{extension}"
    );
    download_verified(&url, expected, fs::File::create(&archive)?, &check)?;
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
    let payload = unpacked.join(folder);
    let mut probe = Command::new(executable(&payload));
    probe.arg("--version");
    run(probe, temp.path(), &check).context("无法运行下载的组件")?;
    check()?;
    fs::rename(payload, root.join(VERSION))?;
    Ok(())
}

pub(super) fn download_verified(
    url: &str,
    expected: &str,
    mut file: impl Write,
    check: impl Fn() -> Result<()>,
) -> Result<()> {
    check()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let mut hash = Sha256::new();
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .timeout(Duration::from_secs(600))
            .build()?;
        let download = async {
            let mut response = client.get(url).send().await?.error_for_status()?;
            while let Some(chunk) = response.chunk().await? {
                check()?;
                file.write_all(&chunk)?;
                hash.update(&chunk);
            }
            Ok::<_, anyhow::Error>(())
        };
        tokio::pin!(download);
        loop {
            tokio::select! {
                result = &mut download => return result,
                _ = tokio::time::sleep(Duration::from_millis(100)) => check()?,
            }
        }
    })?;
    ensure!(
        format!("{:x}", hash.finalize()) == expected,
        "组件下载校验失败，请重试"
    );
    Ok(())
}

fn run(command: Command, dir: &Path, check: impl Fn() -> Result<()>) -> Result<()> {
    run_with_timeout(command, dir, check, Duration::from_secs(60 * 60))
}

fn diagnostic_tail(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(8192);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(8192).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn run_with_timeout(
    mut command: Command,
    dir: &Path,
    check: impl Fn() -> Result<()>,
    timeout: Duration,
) -> Result<()> {
    check()?;
    let started = std::time::Instant::now();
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
        if let Err(error) = check().and_then(|_| {
            ensure!(started.elapsed() < timeout, "PDF 组件运行超时，请重试");
            Ok(())
        }) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let diagnostic = diagnostic_tail(&log).unwrap_or_default();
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
    components: &Path,
    path: &Path,
    options: &crate::ParseOptions,
    figures: &Path,
    check: impl Fn() -> Result<()>,
) -> Result<String> {
    let dir = tempfile::tempdir()?;
    let output = dir.path().join("note.md");
    let mut command = Command::new(executable(&components.join("xberg").join(VERSION)));
    command
        .args([
            "extract",
            "--no-config-discovery",
            "--no-cache",
            "true",
            "--content-format",
            "markdown",
            "--page-markers",
            "true",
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
    if options.layout || options.tables {
        command.args([
            "--layout",
            "true",
            "--use-layout-for-markdown",
            "--layout-table-model",
            if options.tables { "tatr" } else { "disabled" },
        ]);
    }
    if options.ocr {
        command.args(["--config-json", r#"{"ocr":{"backend":"paddle-ocr","language":"ch","paddle_ocr_settings":{"model_version":"pp-ocrv6","model_tier":"small"}}}"#, "--ocr-scanned-pages"]);
    } else {
        command.args(["--ocr", "false"]);
    }
    command.arg(path);
    run(command, dir.path(), check)?;
    Ok(fs::read_to_string(output)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_download_observes_cancellation() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let started = std::time::Instant::now();
        let result = download_verified(&url, "", std::io::sink(), || {
            ensure!(started.elapsed() < Duration::from_millis(180), "cancelled");
            Ok(())
        });
        assert_eq!(result.unwrap_err().to_string(), "cancelled");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn deadline_reaps_process_and_diagnostics_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("diagnostic");
        fs::write(&log, format!("{}end", "x".repeat(10000))).unwrap();
        let tail = diagnostic_tail(&log).unwrap();
        assert_eq!(tail.len(), 8192);
        assert!(tail.ends_with("end"));
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.arg("--list");
        let error = run_with_timeout(command, dir.path(), || Ok(()), Duration::ZERO).unwrap_err();
        assert!(error.to_string().contains("超时"));
    }
}
