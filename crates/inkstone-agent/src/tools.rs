pub use inkstone_tools::{Scope, Source, ToolHost, hash};
use serde_json::{Value, json};
pub fn definitions() -> Vec<Value> {
    let entries = [
        (
            "search_web",
            "使用 DeepSeek 搜索公开网页，返回标题、URL、摘要和发布日期。query 支持 site:、lang:、after:、before:。需要配置 DeepSeek 联网密钥。不要发送笔记原文或敏感资料，只发送完成任务所需的关键词。",
            json!({"query":{"type":"string","minLength":1,"maxLength":128},"count":{"type":"integer","minimum":1,"maximum":10}}),
            vec!["query"],
        ),
        (
            "read_webpage",
            "使用 DeepSeek 抓取公开网页的 Markdown 正文。start/limit 是 Unicode 字符偏移/数量（不是字节）；单次默认 12000、最多 20000 字符。next_start 非空时继续读取。网页 URL 用于引用，不能替代 read_note 的笔记读取来源。",
            json!({"url":{"type":"string","maxLength":8192},"start":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":20000}}),
            vec!["url"],
        ),
        (
            "list_notes",
            "分页列出授权范围内的 Markdown 笔记和 PDF。PDF 以原文件路径列出，优先读取解析附件，其次读取 PDF 自身。",
            json!({"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec![],
        ),
        (
            "search_notes",
            "按正文或文件名检索笔记，可用不同关键词继续查找",
            json!({"query":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec!["query"],
        ),
        (
            "read_note",
            "读取笔记 UTF-8 字节范围，单次最多 12000 字节，继续使用 next_start",
            json!({"path":{"type":"string"},"start":{"type":"integer"},"end":{"type":"integer"}}),
            vec!["path"],
        ),
        (
            "outline",
            "分页查看大纲",
            json!({"path":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec!["path"],
        ),
        (
            "links",
            "分页查看双链及反链",
            json!({"path":{"type":"string"},"offset":{"type":"integer"},"limit":{"type":"integer"}}),
            vec!["path"],
        ),
        (
            "create_note",
            "提出新建 Markdown 笔记供用户审阅。path 为授权范围内尚不存在的库内相对路径（含 .md），content 为完整正文。用户接受后才创建。",
            json!({"path":{"type":"string"},"content":{"type":"string"}}),
            vec!["path", "content"],
        ),
        (
            "propose_replacements",
            "局部修改优先使用。每篇提供 read_note 来源编号、其中唯一的非空原文和替换文本；无需读取整篇。仅生成审阅提案。",
            json!({"changes":{"type":"array","items":{"type":"object","properties":{"path":{"type":"string"},"source":{"type":"string"},"original":{"type":"string"},"replacement":{"type":"string"},"reason":{"type":"string"}},"required":["path","source","original","replacement","reason"],"additionalProperties":false}}}),
            vec!["changes"],
        ),
        (
            "propose_changes",
            "提出一组相互依赖的修改供用户审阅，绝不会写入文件。content 为完整新正文；当前选区则仅为新选区内容。先读后改；独立修改分别提案。",
            json!({"changes":{"type":"array","items":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"},"reason":{"type":"string"}},"required":["path","content","reason"],"additionalProperties":false}}}),
            vec!["changes"],
        ),
    ];
    entries.into_iter().map(|(name, description, properties, required)| json!({"type":"function","function":{"name":name,"description":description,"parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}})).collect()
}
