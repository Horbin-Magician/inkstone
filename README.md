# 墨砚

墨砚是一款用 Rust 和 GPUI 构建的中文桌面笔记应用。打开一个本地文件夹即可作为笔记库，笔记以 Markdown 文件保存。你可以在源码、实时预览和阅读模式间切换，也可以分屏对照同一篇笔记。

## 安装与首次使用

Windows x64 可选择安装器或便携 ZIP，Apple Silicon Mac 可下载 DMG。发行包见 [GitHub Releases](https://github.com/Horbin-Magician/inkstone/releases)，版本改动见 [0.7.2 发布说明](docs/releases/0.7.2.md)。

1. 启动墨砚，选择已有笔记文件夹，或创建一个新库。
2. 在左侧文件列表打开一篇笔记，或按 `Ctrl+N`（macOS 为 `Cmd+N`）新建笔记。
3. 在源码或实时预览模式中右键正文，可快速插入表格、代码块、公式块，或从子菜单设置标题、列表和文本格式。光标在表格内时还可编辑行列与对齐。也可在行首输入 `/table` 或 `/math` 后按 Enter；只输入 `/` 浏览全部块选项。
4. 按 `Ctrl+S`（macOS 为 `Cmd+S`）保存到原文件。

## 整理和使用笔记

- **查找与关联**　按文件名打开笔记，或用全文搜索查找正文。输入 `[[` 可补全双链，通过反向链接查看哪些笔记引用了当前页。大纲可跳转到当前笔记的标题。
- **文件属性**　在右侧「属性」中编辑 Markdown、本地图片和 PDF 的字段。笔记使用 YAML frontmatter，附件使用同目录的 `.inkstone-<文件名>.properties.yaml`。向当前笔记库添加 PDF 后，墨砚会在后台识别内嵌属性和首页 DOI，识别到明确的 DOI 时会将该标识符发送给 Crossref 补全出版信息。在文件树右键 PDF 可选择「识别论文属性」，为已有记录补上缺失字段。
- **PDF 转 Markdown**　默认在导入 PDF 后自动识别元信息并生成 Markdown 附件，可在「设置 → PDF 解析」关闭。缺少所选组件时，点击状态栏的「PDF 解析组件待下载」，再点对应任务的「重试」即可下载并解析。也可以在文件树右键 PDF 选择「解析为 Markdown」即开始后台解析。已有 Markdown 附件时，手动重新解析会保留原附件，并将新结果另存为同目录的「文件名-解析稿-序号.md」普通笔记，可随笔记库同步。首次使用时按需安装 Xberg 本地引擎，可在「设置 → PDF 解析」中分别启用论文版面、表格结构、中文扫描识别和独立公式识别。启用「独立公式」后，Rust 在本机运行 ONNX 模型，将检测到的独立公式转为可编辑的 LaTeX 块，并附原式截图供核对。无法确定正文位置时，公式按页附在文末。所需模型首次使用时下载并缓存，文档在本机转换。解析结果和插图保存在 PDF 旁的隐藏附件 `.inkstone-<文件名>.parsed.md` 中。文件图标从淡色开始，随解析阶段由下向上填实。打开 PDF 后，点击工具栏最右侧的「Markdown」即可在普通笔记标签页中阅读、编辑、搜索或分屏查看解析内容。编辑会保存到该附件。点击右上角的「返回 PDF 原文」按钮可回到原来的阅读位置。
- **后台任务**　点击右下角「回收站管理」右侧的「后台任务管理」，可在当前工作区的弹窗中查看论文识别、附件扫描和链接检查的状态。每个工作区最多同时运行两个任务；排队中和运行中的任务可取消，失败或取消后可重试。
- **同步与恢复**　WebDAV 可在设备间同步笔记库。需要找回内容时，可查看单篇笔记的版本历史，或从整库备份恢复。同步、备份和导出的操作见 [使用指南](docs/GUIDE.md)。
- **MCP 共享与审阅**　在「设置 → MCP」选择要共享的选区、笔记、PDF 或目录，允许 Codex、Claude Code 等本地客户端检索快照并提交修改提案。在右侧栏「修改审阅」核对差异，确认后才应用。首次使用可从 MCP 设置中复制接入命令，详见 [MCP 使用指南](docs/MCP.md)。

## 从源码运行

仓库通过 `rust-toolchain.toml` 固定 Rust 1.97.0。macOS 需要 Xcode Command Line Tools，Windows 需要 Visual Studio 2022 C++ Build Tools 和 Windows SDK。

在仓库根目录运行以下命令，再从文件列表打开《欢迎》体验示例笔记库。

```sh
cargo run --locked --bin inkstone -- demo-vault
```

可将 `demo-vault` 替换为自己的笔记库路径，或省略 `-- demo-vault`，启动后选择文件夹。自动测试和原生验收请使用示例库或临时库。 使用 MCP 时先运行 `cargo build --locked --bin inkstone-mcp`，让桌面程序能在同一目录找到适配器。

## 开发与验证

Cargo workspace 的成员分工如下。

| Crate | 职责 |
| --- | --- |
| [inkstone-core](crates/inkstone-core) | Markdown 解析与编辑规则、文件存储、索引、搜索、备份和导出 |
| [inkstone-tools](crates/inkstone-tools) | 工具定义、共享快照、笔记检索、来源与修改提案 |
| [inkstone-mcp](crates/inkstone-mcp) | 本机通信与 stdio MCP 适配器，生成可执行文件 `inkstone-mcp` |
| [inkstone-pdf](crates/inkstone-pdf) | 打开 PDF、识别公式并将论文转换为带图片引用的 Markdown |
| [inkstone-desktop](crates/inkstone-desktop) | GPUI 编辑器、工作区、原生窗口、共享授权和修改审阅，生成可执行文件 `inkstone` |

在仓库根目录构建和检查整个工作区：

```sh
cargo build --release --locked --bin inkstone --bin inkstone-mcp
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

运行 `cargo test --locked -p inkstone-tools -p inkstone-mcp` 可以单独验证笔记工具、本机连接和 stdio 协议。桌面构建显式启用核心库的 `graphics` 功能，用于原生预览和笔记导出。

本地通过 Cargo 启动时，可在首次构建后运行 `python3 packaging/pdfium.py mac-arm64 target/debug` 安装 PDF 阅读引擎。Windows x64 使用 `python packaging/pdfium.py win-x64 target/debug`。发行包自带引擎。

只验证核心逻辑可运行 `cargo test --locked -p inkstone-core`。运行万篇笔记的核心基准可用 `cargo run --release --locked -p inkstone-core --example benchmark -- 10000`。桌面 CI 在 macOS 和 Windows 上运行工作区检查。原生验收范围见 [验证指南](docs/TESTING.md)。

macOS 本地开发可运行以下命令生成并打开应用包。发行构建、签名、公证与校验步骤见 [原生打包指南](packaging/README.md)。

```sh
bash packaging/macos/bundle.sh
open target/debug/墨砚.app
```

## 进一步阅读

- [项目状态](docs/STATUS.md)记录已实现的功能、平台支持范围和待验收事项。
- [Markdown 支持矩阵](docs/MARKDOWN_SUPPORT.md)列出各类语法的呈现方式与限制。
- [架构说明](docs/ARCHITECTURE.md)介绍模块职责、依赖方向和数据边界。
- [编辑器补丁](docs/EDITOR_PATCH.md)说明第三方组件的本地改动与升级要求。
