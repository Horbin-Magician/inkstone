# 原生构建与发布

参考 Rotor 的原生发布流程：锁定工具链和依赖、构建后打包、清单校验、版本标签校验、全平台成功后发布。
版本源为根 Cargo workspace；Python 3.10+；Windows 无需 pip 包，macOS 需先运行 `python -m pip install -r packaging/macos/requirements.txt`。

```powershell
python packaging/package.py target/package-local
python -m unittest discover -s packaging -p "test_*.py"
```

输出目录必须不存在。脚本每次先构建 release，再复制当前产物，禁止复用手工指定的旧二进制。
桌面程序和本地 MCP 适配器必须同目录安装。macOS 将 `inkstone` 和 `inkstone-mcp` 放在 `墨砚.app/Contents/MacOS/`，先签署适配器再签署应用。Windows 将两个 EXE 放在安装目录或便携包根目录，卸载时同时移除。清单验证会检查两个可执行文件是否齐全。
Windows 需要 MSVC C++ Build Tools、Windows SDK 和 NSIS 3（可通过 `NSIS_MAKENSIS` 指定 makensis.exe）。
产物为 x64 便携 ZIP、当前用户安装器 EXE；随包附带 x64 Visual C++ 运行库 DLL，无需另装 Visual C++ 运行库。安装器无需管理员权限，卸载保留用户创建的文件及应用数据。
Windows 程序内嵌多尺寸应用图标；安装器和卸载器使用同一图标。安装时创建当前用户的桌面与开始菜单快捷方式，卸载时移除这两个快捷方式。
更新图标原稿后，安装 Pillow 并运行 `python packaging/windows/generate_icon.py`，重新生成并提交 `crates/inkstone-desktop/assets/inkstone.ico`。生成器去除原稿为 macOS Dock 预留的透明边距，保持图案比例，并输出 16–256 像素的 Windows 图标（含常见缩放比例需要的 20、40、96 像素）。正常构建使用已提交的 ICO，无需 Pillow。
macOS 仅提供 Apple Silicon 构建，需要 Xcode Command Line Tools，输出 DMG 和 app.tar.gz；未配置 Apple 凭据时应用使用临时签名。
CI 使用 Apple Silicon runner 构建 macOS 发行包。
DMG 按源文件逻辑大小额外预留 20% 和 64 MiB 的文件系统空间，避免自动估算容量不足。
包内包含使用指南、许可和 `resources.json`。资源清单分别记录普通文件的 SHA-256 和符号链接的目标，链接不展开读取；包外 `.sha256` 校验下载完整性；校验和不等同于数字签名。
当前没有 Windows 发行签名。macOS 支持以下 Developer ID 签名和公证流程。应用内支持检测、下载并校验更新，macOS 可在应用内确认安装，Windows 启动安装器完成更新。

## macOS 签名与公证

沿用 Rotor 的 Keychain 凭据方式，先安装包含私钥的 Developer ID Application 证书，并通过 `xcrun notarytool store-credentials` 保存公证凭据。已有的同团队 profile 可以复用。

```sh
export APPLE_SIGNING_IDENTITY='Developer ID Application: YOUR NAME (TEAM_ID)'
export APPLE_NOTARY_PROFILE=rotor-release
python packaging/package.py target/package-signed --signed
```

`--signed` 要求完整凭据，缺失即失败；仅设置一个环境变量也会失败。可用 `APPLE_NOTARY_KEYCHAIN` 指定 profile 所在钥匙串。私钥和公证密码不写入仓库。

流程依次完成 Hardened Runtime 与安全时间戳签名、应用 ZIP 公证、装订并验证票据、Gatekeeper 验证，然后生成包含已公证应用的归档和 DMG。DMG 再独立签名、公证、装订并通过 Gatekeeper 验证，最后生成下载校验和。资源清单在应用装订后生成。任一步失败时产物不可分发，重试需使用新输出目录。

GitHub Actions 的候选打包和正式发布均要求 macOS 签名与公证成功，缺失凭据时失败，不回退到临时签名。发布工作流将 Secrets 传递给复用的打包工作流。

仓库 Actions Secrets 需配置：

- `APPLE_CERTIFICATE_P12_BASE64`：包含私钥的 Developer ID Application P12，Base64 编码。
- `APPLE_CERTIFICATE_PASSWORD`：P12 导出密码。
- `APPLE_SIGNING_IDENTITY`：完整 Developer ID Application 证书名称。
- `APPLE_ID`、`APPLE_TEAM_ID`、`APPLE_APP_SPECIFIC_PASSWORD`：Apple 公证账号、团队和应用专用密码。

Runner 将证书导入临时钥匙串并保存公证 profile；无论成功或失败都清理钥匙串和证书文件。不要将这些值写入仓库或日志。

## 发布

1. 修改根 `Cargo.toml` 版本并运行 `cargo check --workspace` 更新锁文件，提交版本修改。
2. 写入并提交 `docs/releases/<版本>.md`，完成工作区测试和打包检查。
3. `python packaging/release.py <版本> --dry-run` 检查版本、说明、干净工作区和标签。
4. `python packaging/release.py <版本>` 创建标签并原子推送当前分支和标签。

`publish.yml` 校验标签与 Cargo 版本一致，执行 Windows / macOS 测试并打包。
所有平台成功后先上传附件至草稿，重新下载全部草稿附件并校验完整平台清单与校验和，再公开 GitHub Release。失败时不会公开不完整版本。
重试时若草稿遗留额外附件，校验会拒绝发布；应核对并移除草稿中的旧附件后重试。
已存在的正式 Release 不覆盖；草稿可通过手动运行工作流重试。手动运行必须选择对应版本标签。
日常 `package.yml` 支持手动构建候选产物，不发布 Release。
CI 将待发布文件写入 runner 临时目录，与 Cargo 依赖缓存隔离；分支检查会取消同一分支的旧任务，版本标签只触发发布工作流。

## 安装界面资源

Windows 使用纸白背景、墨色文字与现有应用图标，支持 DPI 缩放；安装完成页可直接启动应用。引导文案提供中英文版本，安装与卸载共用品牌页眉。
`packaging/windows/assets/` 中的 BMP 是已提交的构建输入。修改视觉资源时，安装 Pillow 11.3.0 并运行 `python packaging/windows/generate_installer_art.py`；正常打包无需 Pillow。

macOS DMG 使用 640 × 400 的暖白窗口，仅并列显示墨砚和 Applications。背景包含连接箭头、“将墨砚拖入 Applications 文件夹”和安装后打开应用的说明。DMG 不再附带使用指南；许可放在隐藏的 `.support` 目录，根目录 `.resources.json` 校验文件内容及 Applications 等符号链接的目标。`app.tar.gz` 仍保留原来的指南、许可和目录结构。

DMG 在临时可写磁盘上生成 Finder 布局和背景别名，再转为压缩的只读镜像，因此背景不依赖构建机器的路径。此步骤使用 `packaging/macos/requirements.txt` 中锁定的依赖，无需启动 Finder 或授权 AppleScript；CI 自动安装这些依赖。
背景资源 `packaging/macos/background.tiff` 包含普通与 Retina 两种分辨率。调整文案或图形时，在 macOS 安装 Pillow 11.3.0 并运行 `python packaging/macos/generate_background.py`；正常打包无需 Pillow。图标位置与窗口尺寸定义在 `packaging/macos/dmg_layout.py`。

## 应用内更新

“设置 → 关于与更新”支持检查正式版本、查看更新说明、下载、取消和重试；macOS 应用菜单也提供“检查更新…”。
使用 GitHub Releases latest API 和语义版本比较，Windows x64 匹配 `-setup.exe`，macOS Apple Silicon 匹配 `.dmg`。发布流程无需新增附件，沿用同版本的 `.sha256` 文件；不提示降级或预发布版本。
附件必须来自本仓库同一版本，下载有大小与超时限制，下载完成及安装前均校验 SHA-256。校验和只校验完整性，信任来源是 HTTPS 和本项目的 GitHub 发布权限，不等同于 Rotor 的更新数字签名。

临时包位于应用数据目录的 `updates/update-*`。安装前退出、下载失败或取消会清理临时包。macOS 后台只读挂载 DMG，将新版复制到安装目录所在卷，核对应用标识、版本和代码签名后原子替换，再清理临时包。保存笔记、退出并重新打开应用即可使用新版。Windows 启动安装器后保留临时包，可用“显示安装包”定位并在安装后手动清理。
取消在网络读写之间生效；连接等待期间显示“正在取消下载”，请求返回或超时后完成清理。
