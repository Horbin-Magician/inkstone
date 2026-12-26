//! The tool catalog and strict input decoding share the same definitions.
//! No request can name a vault, change the grant, or approve an edit.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;

pub struct Definition {
    pub name: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub schema: Map<String, Value>,
}

macro_rules! tools {
    ($($variant:ident($params:ty) => $name:literal, $read:literal, $description:literal;)*) => {
        #[derive(Debug, Serialize, Deserialize)]
        #[serde(tag = "name", content = "arguments", deny_unknown_fields)]
        pub enum Call {
            $(#[serde(rename = $name)] $variant($params),)*
        }

        impl Call {
            pub fn name(&self) -> &'static str {
                match self { $(Self::$variant(_) => $name,)* }
            }

            pub fn parse(name: &str, arguments: Value) -> anyhow::Result<Self> {
                Ok(match name {
                    $($name => Self::$variant(serde_json::from_value(arguments)?),)*
                    _ => anyhow::bail!("未知工具"),
                })
            }

            pub fn catalog() -> Vec<Definition> {
                vec![$(Definition {
                    name: $name,
                    description: $description,
                    read_only: $read,
                    schema: schemars::schema_for!($params).to_value().as_object().unwrap().clone(),
                },)*]
            }
        }
    }
}

tools! {
    Context(Empty) => "get_context", true,
        "查看用户在墨砚共享的快照范围、当前文件和文件数量。路径均相对笔记库，选区以外的内容不可见。";
    List(Page) => "list_notes", true,
        "分页列出共享的 Markdown 笔记和 PDF 的相对路径。每页默认 20 条，最多 50 条。";
    Search(Search) => "search_notes", true,
        "按正文、标题或别名检索快照，返回片段和来源。修改前还须使用 read_note 读取目标。";
    Read(Read) => "read_note", true,
        "分段读取 Markdown 或 PDF（优先解析稿）。start、end 是共享内容的 UTF-8 字节偏移，左闭右开。每次最多 12000 字节，使用 next_start 续读至 total_bytes。";
    Outline(NotePage) => "get_outline", true,
        "分页读取笔记或论文的大纲，标题位置是共享内容的 UTF-8 字节偏移。";
    Links(NotePage) => "get_links", true,
        "查看共享范围内的出链和反向链接，offset、limit 分别用于两个列表。";
    Properties(NotePage) => "get_properties", true,
        "分页读取笔记的 YAML 属性或 PDF 附件属性。只共享选区时不可用。";
    Open(Note) => "open_note", false,
        "在墨砚中打开已共享的笔记或 PDF。仅在用户需要查看文件时使用。";
    Reveal(Citation) => "reveal_source", false,
        "在墨砚定位本连接的 read_note 或 search_notes 返回的 source.id。内容已经变化时只打开文件。";
    Create(Edit) => "propose_create", false,
        "提议新建一篇 Markdown 笔记。只能使用共享范围内不存在的相对路径。仅创建审阅提案。";
    Replace(Batch<Replacement>) => "propose_replacements", false,
        "提议局部替换。每篇使用 read_note 返回的 source.id 和此片段中唯一的非空原文。一组关联修改须一次提交，用户审阅后才应用。";
    Changes(Batch<Edit>) => "propose_changes", false,
        "提议整篇修改或新建。先完整读取已有目标，选区模式只提交选区的新内容。相互依赖的修改与新建须放入同一组，一篇一个条目。仅创建审阅提案。";
    Status(ProposalId) => "get_proposal_status", true,
        "查询本连接创建的提案状态。in_editor 表示用户已接受到编辑器，尚未保证落盘。";
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub query: String,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Read {
    pub path: PathBuf,
    pub start: Option<usize>,
    pub end: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotePage {
    pub path: PathBuf,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub path: PathBuf,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub source: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposalId {
    pub proposal_id: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub path: PathBuf,
    pub content: String,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub path: PathBuf,
    pub source: String,
    pub original: String,
    pub replacement: String,
    pub reason: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Batch<T> {
    pub changes: Vec<T>,
}
