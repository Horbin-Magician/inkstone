use super::*;
use std::process::Command;

fn run(command: &mut Command, message: &str) -> Result<String> {
    let output = command.output().with_context(|| message.to_owned())?;
    ensure!(
        output.status.success(),
        "{message}：{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn check_bundle(bundle: &Path, version: &str) -> Result<()> {
    ensure!(
        bundle.symlink_metadata()?.file_type().is_dir(),
        "应用路径无效"
    );
    let plist = bundle.join("Contents/Info.plist");
    for (key, expected) in [
        ("CFBundleIdentifier", "app.inkstone.desktop"),
        ("CFBundleExecutable", "inkstone"),
        ("CFBundleShortVersionString", version),
    ] {
        let value = run(
            Command::new("/usr/bin/plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&plist),
            "无法读取应用信息",
        )?;
        ensure!(value == expected, "应用信息不匹配：{key}（{value}）");
    }
    Ok(())
}

pub(super) fn install(image: &Path, version: &str) -> Result<()> {
    let executable = std::env::current_exe()?.canonicalize()?;
    let bundle = executable.ancestors().nth(3).context("无法定位当前应用")?;
    ensure!(
        bundle.extension().is_some_and(|ext| ext == "app")
            && executable.ends_with("Contents/MacOS/inkstone"),
        "请从已安装的墨砚应用运行更新"
    );
    install_image(image, bundle, env!("CARGO_PKG_VERSION"), version)
}

fn install_image(image: &Path, bundle: &Path, current: &str, version: &str) -> Result<()> {
    let parent = bundle.parent().context("无法定位安装目录")?;
    let staging = tempfile::Builder::new()
        .prefix(".inkstone-update-")
        .tempdir_in(parent)
        .context("安装目录不可写，请确认墨砚已安装到可写位置")?;
    let staged = staging.path().join("墨砚.app");
    let mount = tempfile::tempdir()?;
    run(
        Command::new("/usr/bin/hdiutil")
            .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
            .arg(mount.path())
            .arg(image),
        "无法挂载更新镜像",
    )?;
    let copied = run(
        Command::new("/usr/bin/ditto")
            .arg(mount.path().join("墨砚.app"))
            .arg(&staged),
        "无法复制新版应用",
    );
    if let Err(error) = run(
        Command::new("/usr/bin/hdiutil")
            .arg("detach")
            .arg(mount.path()),
        "无法卸载更新镜像",
    ) {
        // Never recursively remove a directory while a volume is mounted there.
        let _ = mount.keep();
        return Err(error);
    }
    copied?;
    check_bundle(&staged, version)?;
    run(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&staged),
        "新版应用签名校验失败",
    )?;

    // Serialize concurrent installers across windows/processes and reject stale targets.
    let lock = File::open(parent)?;
    lock.try_lock().context("安装目录正忙，请稍后重试")?;
    check_bundle(bundle, current)?;
    crate::vault::rename_atomic(&staged, bundle, true).context("无法替换已安装的墨砚应用")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn verified_image_replaces_only_the_expected_installation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("Installed App.app");
        let payload = root.path().join("payload");
        let source = payload.join("墨砚.app");
        let image = root.path().join("update.dmg");
        for (bundle, version) in [(&target, "1.0.0"), (&source, "2.0.0")] {
            let contents = bundle.join("Contents");
            fs::create_dir_all(contents.join("MacOS"))?;
            fs::write(
                contents.join("Info.plist"),
                include_str!("../../../../packaging/macos/Info.plist")
                    .replace("@VERSION@", version),
            )?;
            fs::copy("/usr/bin/true", contents.join("MacOS/inkstone"))?;
        }
        run(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&source),
            "签名失败",
        )?;
        run(
            Command::new("/usr/bin/hdiutil")
                .args(["create", "-fs", "HFS+", "-srcfolder"])
                .arg(&payload)
                .arg(&image),
            "创建测试镜像失败",
        )?;
        assert!(install_image(&image, &target, "1.0.0", "3.0.0").is_err());
        check_bundle(&target, "1.0.0")?;
        install_image(&image, &target, "1.0.0", "2.0.0")?;
        check_bundle(&target, "2.0.0")?;
        assert!(install_image(&image, &target, "1.0.0", "2.0.0").is_err());
        assert_eq!(fs::read_dir(root.path())?.count(), 3);
        Ok(())
    }
}
