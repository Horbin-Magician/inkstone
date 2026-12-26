#![cfg(feature = "stdio")]

use inkstone_mcp::{Event, Events, Server};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(10);

struct Client {
    child: Child,
    output: mpsc::Receiver<String>,
}

impl Client {
    fn start(home: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_inkstone-mcp"))
            .env("XDG_DATA_HOME", home)
            .env("LOCALAPPDATA", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (send, output) = mpsc::channel();
        std::thread::spawn(move || {
            for line in reader.lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, output }
    }
    fn send(&mut self, request: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
    }
    fn response(&self, id: u32) -> Value {
        let line = self.output.recv_timeout(WAIT).expect("no stdio response");
        let response: Value = serde_json::from_str(&line).expect("unexpected stdout");
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], id);
        response
    }
    fn call(&mut self, id: u32, name: &str, args: Value) {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}}))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn next(events: &mut Events) -> Event {
    tokio::time::timeout(WAIT, events.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn stdio_discovers_offline_prompts_once_and_never_replays_a_write() {
    let dir = tempfile::tempdir().unwrap();
    let mut bridge = Client::start(dir.path());
    bridge.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test client","version":"1"}
    }}));
    assert_eq!(
        bridge.response(1)["result"]["serverInfo"]["name"],
        "inkstone-mcp"
    );
    bridge.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    bridge.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    let result = bridge.response(2);
    let tools = result["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 11);
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == "read_note" && t["annotations"]["readOnlyHint"] == true)
    );
    for name in ["apply_changes", "apply_replacements"] {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], false);
        assert_eq!(tool["annotations"]["destructiveHint"], true);
    }
    assert!(
        !tools
            .iter()
            .any(|t| t["name"].as_str().unwrap().contains("propos"))
    );
    bridge.call(3, "get_context", json!({}));
    assert_eq!(bridge.response(3)["result"]["isError"], true);
    bridge.call(4, "read_note", json!({"path":"a.md","start":-1}));
    assert_eq!(bridge.response(4)["error"]["code"], -32602);

    let (server, mut events) = Server::start(&dir.path().join("Inkstone")).unwrap();
    bridge.call(5, "get_context", json!({}));
    let Event::Connect {
        client,
        approve,
        disconnect,
        ..
    } = next(&mut events).await
    else {
        panic!()
    };
    assert_eq!(client, "test client");
    approve.send(false).unwrap();
    assert_eq!(bridge.response(5)["result"]["isError"], true);
    assert!(matches!(next(&mut events).await, Event::Closed(_)));
    drop(disconnect);
    bridge.call(6, "read_note", json!({"path":"a.md"}));
    let Event::Connect {
        id,
        approve,
        disconnect,
        ..
    } = next(&mut events).await
    else {
        panic!()
    };
    approve.send(true).unwrap();
    let Event::Request {
        id: request_id,
        call,
        reply,
    } = next(&mut events).await
    else {
        panic!()
    };
    assert_eq!(id, request_id);
    assert_eq!(call.name(), "read_note");
    reply.send(Ok(json!({"text":"共享正文"}))).unwrap();
    let read = bridge.response(6);
    assert_eq!(read["result"]["structuredContent"]["text"], "共享正文");
    assert!(
        read["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("共享正文")
    );

    bridge.call(
        7,
        "apply_changes",
        json!({"changes":[{"path":"a.md","content":"新正文"}]}),
    );
    let Event::Request { call, reply, .. } = next(&mut events).await else {
        panic!()
    };
    assert_eq!(call.name(), "apply_changes");
    disconnect.send(()).unwrap();
    assert!(matches!(next(&mut events).await, Event::Closed(_)));
    assert!(reply.is_closed());
    assert_eq!(bridge.response(7)["result"]["isError"], true);
    drop(server);
    assert!(events.recv().await.is_none());
}
