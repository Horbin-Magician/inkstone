# 在 Codex 和 Claude Code 中使用墨砚

墨砚提供本机 stdio MCP 服务。你在外部客户端里提问、选择模型和管理会话，在墨砚里决定共享哪些内容、是否应用修改。墨砚默认关闭共享，无需配置模型密钥。

## 第一次接入

1. 启动墨砚，打开一篇笔记。进入 **设置 → MCP**，或在命令面板中搜索 **打开 MCP 设置**。
2. 点 **复制命令**，复制对应客户端的命令。墨砚会填入同目录下 `inkstone-mcp` 的绝对路径。macOS 在终端运行，Windows 使用 PowerShell。Claude Code 的命令在你使用它的项目目录运行，只对你在该项目中的会话生效。
3. 重启客户端。用 `codex mcp list` 或 `claude mcp get inkstone` 检查登记结果。客户端可以在墨砚未运行时发现工具，读取内容需要下一步授权。
4. 在墨砚选中一段文字，再打开 MCP 设置。核对页面显示 **仅选区**，点击 **开始共享** 后关闭设置。回到客户端，试试下面这条指令。
5. 客户端第一次调用工具时，墨砚状态栏会显示 **MCP 待确认**。点击它返回设置，核对范围后选择 **允许** 或 **拒绝**。客户端名称由对方提供，只允许自己刚刚发起的请求。
6. 关闭设置，在右侧栏的 **修改审阅** 中核对提案。点 **查看完整修改** 可以按文件切换、翻页。选择 **应用** 或 **拒绝**。完成后点击状态栏的 **MCP 共享中**，在设置中点 **停止共享**。

> 只通过 inkstone MCP 处理我共享的内容。先用 get_context 核对范围，再读取选区，帮我把这段话改得更简洁。保留原意和引用，提交修改提案后停下来等我审阅。不要使用终端或文件编辑工具修改文件。

外部客户端如果另有文件系统或终端权限，可以绕过这条审阅路径。需要限制访问时，让客户端在笔记库以外的项目工作，并配置合适的文件访问权限。模型服务可能收到客户端读取的资料，分享前请确认客户端和服务商的数据处理方式。

### 手动登记或从源码运行

源码开发先在仓库根目录构建两个程序，再启动桌面端。仅运行 `cargo run --bin inkstone` 不会构建适配器。

```sh
cargo build --locked --bin inkstone --bin inkstone-mcp
cargo run --locked --bin inkstone -- demo-vault
```

也可以自行登记。以下示例假定应用安装在 macOS 的“应用程序”目录。源码构建使用 `target/debug/inkstone-mcp` 的绝对路径，Windows 使用安装目录下的 `inkstone-mcp.exe`。移动或重装到其他位置后需更新登记路径。

```sh
codex mcp add inkstone -- '/Applications/墨砚.app/Contents/MacOS/inkstone-mcp'
claude mcp add --scope local --transport stdio inkstone -- '/Applications/墨砚.app/Contents/MacOS/inkstone-mcp'
```

移除登记可以运行 `codex mcp remove inkstone` 或在原项目中运行 `claude mcp remove inkstone --scope local`。更多配置选项见 [Codex 文档](https://developers.openai.com/codex/mcp/)和 [Claude Code 文档](https://code.claude.com/docs/en/mcp)。墨砚只复制命令，不会自动更改客户端配置。

## 共享什么

一次共享对应一份快照。切换标签、移动光标和继续编辑都不会更新快照。要让客户端看到新内容，请停止共享，再重新选择范围并开始共享。

| 范围 | 客户端能读到的内容 |
| --- | --- |
| 当前文件或选区 | 聚焦编辑区的当前内容，包含未保存编辑。单个非空选区只共享选中文字，不提供整篇属性。多个选区或光标需先合并，中文输入法组词需先完成。 |
| PDF | 划选时只共享该页选中文字。整篇共享会包含附件属性，正文优先读 Markdown 解析稿，否则尝试提取 PDF 文本。阅读器和解析稿均以原 PDF 的路径提供，只读。 |
| 指定笔记或 PDF | 使用逗号分隔库内相对路径，例如 `计划/周报.md,资料/论文.pdf`。可以预先指定拟新建的 Markdown 路径。 |
| 指定文件夹 | 使用一个已存在的相对目录，例如 `项目/墨砚`，包含其子目录。 |
| 整个笔记库 | 共享库内符合条件的 Markdown 和 PDF。开启前请核对排除路径。 |

指定文件、文件夹和整库范围读取已保存版本。排除项填写库内文件或目录的相对路径，用逗号分隔。隐藏文件和符号链接不能作为笔记共享。独立文件窗口仅允许当前文件或选区。路径始终相对笔记库，不要传绝对路径或 `..`。

同一应用数据目录一次只能有一个窗口共享。每个连接都需单独确认，45 秒内未确认会拒绝，最多同时接入 8 个连接。可逐个断开。停止共享、切换笔记库或关闭共享窗口会撤销授权，不会撤回客户端已经收到的数据。最近调用只在共享期间列出客户端名、工具名和结果状态。

## 工具

先调用 `get_context`。路径使用工具返回的相对路径。分页参数 `offset` 从 0 开始，`limit` 默认为 20，最大为 50。单篇可索引的 Markdown 或 PDF 提取文字上限为 4 MiB。

| 工具 | 用法 |
| --- | --- |
| `get_context` | 无参数。返回 `scope`、`current_path`、`folder`、`total` 和 `snapshot`。 |
| `list_notes` | 分页返回 `paths`、`next_offset`、`total`。仅列出快照已有文件。 |
| `search_notes` | 传 `query` 和可选分页参数。返回正文匹配与来源、标题或别名匹配。 |
| `read_note` | 传 `path`，可选 `start`、`end`。按 UTF-8 字节偏移读取左闭右开区间，每次最多 12000 字节。把 `next_start` 作为下一次的 `start`，直到等于 `total_bytes`。选区内偏移从 0 开始。 |
| `get_outline` | 传 `path` 和可选分页参数，读取标题和位置。 |
| `get_links` | 传 `path` 和可选分页参数，分别分页返回共享范围内的出链和反链。 |
| `get_properties` | 传 `path` 和可选分页参数，读取 YAML 或 PDF 附件属性。选区模式不可用。 |
| `open_note` | 传 `path`，在墨砚打开共享文件。 |
| `reveal_source` | 在 `source` 中传入本连接读取或搜索得到的 `source.id`。内容改变时只打开文件。原生 PDF 来源打开对应 PDF。 |
| `propose_create` | 传 `path`、`content` 和可选 `reason`，提议在允许的路径新建一篇 Markdown。 |
| `propose_replacements` | 传 `changes` 数组，每项提供 `path`、`source`、`original`、`replacement`、`reason`。原文须在该次 `read_note` 片段中唯一。 |
| `propose_changes` | 传 `changes` 数组，每项提供 `path`、`content` 和可选 `reason`。已有目标须先完整读取。选区模式只传选区的新文字，墨砚负责保留其余内容。可同组提议修改和新建。 |
| `get_proposal_status` | 传 `proposal_id`，只能查询本连接提交的提案。 |

例如，`read_note` 读取了 `项目/周报.md` 后，向 `propose_replacements` 提交以下参数。用实际返回的 `source.id` 替换示例值。

```json
{
  "changes": [
    {
      "path": "项目/周报.md",
      "source": "Sexample-1",
      "original": "本次工作目前已经完成。",
      "replacement": "本次工作已完成。",
      "reason": "删去重复的时间表达"
    }
  ]
}
```

搜索结果可以定位，修改必须使用当前连接的读取记录。相互依赖的修改放在同一组，每组最多 100 篇，每个目标只能出现一次，已有待审阅提案的路径需先处理。单篇修改后全文最多 1 MiB，每组修改后合计最多 4 MiB，原文合计最多 16 MiB。

## 审阅、保存与恢复

提案返回 `proposal_id` 和 `pending`。MCP 没有接受、拒绝、删除、移动或直接写入工具。停止共享后，已提交的提案仍可在墨砚处理。

- 单篇已打开的笔记经确认后进入编辑器，状态为 `in_editor`。可以撤销，使用正常保存命令写入。该状态只表示接受到了编辑器。
- 其他提案先记录 `applying`，再核对所有文件的原文。写入时逐篇复核，遇到失败或用户停止时保留已完成的写入。全部写入为 `written`，其余为 `incomplete`。请查看逐篇结果，需要时从版本历史恢复。
- 拒绝后状态为 `rejected`。重启时未完成的应用标为 `interrupted`，不会自动重放。发现内容冲突时，先核对现有文件和提案，再共享新快照。
- 审阅记录包含修改前后的**完整正文**，即使只共享选区，也需在本机保留全文用于还原和核对。记录按库保存在应用数据目录的 `reviews/` 中，不进入笔记库同步。用 **清除已处理** 清理历史。列表最多保存 200 个文件条目，前后正文合计不超过 64 MiB。

## 排查连接

- **已登记但无法读取**　确认墨砚已打开共享，客户端和桌面端在同一台电脑、同一用户下运行。macOS 默认使用 `~/.local/share/Inkstone`，指定绝对路径 `XDG_DATA_HOME` 时使用其下的 `Inkstone`。Windows 使用 `%LOCALAPPDATA%\Inkstone`。
- **断开后第一次调用报错**　旧连接失效后不会自动重发请求。先核对墨砚中的待审阅提案，再调用 `get_context` 建立新连接。重新读取目标获取新来源编号。
- **找不到适配器**　从源码运行时确认两个程序在同一构建目录。使用应用包时请完整安装，避免只复制桌面可执行文件。
- **从旧版升级**　内置对话、模型设置、密钥输入和联网检索已移除。新版不读取、迁移或删除旧的 `agent-settings.json`、`agent-secrets.json` 和 `agent/`。旧密钥文件可能含明文凭据，旧会话可能含笔记与待处理修改。确认备份和保留需求后，可自行清理这些旧文件。
