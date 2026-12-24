use super::config::*;
use super::*;
use serde_json::{Value, json};
use std::io::Write;

fn parse(input: &Value) -> Launch {
    serde_json::from_value(input.clone()).unwrap()
}
fn reject_changes(valid: Value, changes: &[(&str, Value)]) {
    let root = "/state";
    parse(&valid).validate(root).unwrap();
    for (field, value) in changes {
        let mut bad = valid.clone();
        bad[*field] = value.clone();
        assert!(
            parse(&bad).validate(root).is_err(),
            "accepted {field}: {value}"
        );
    }
}
#[test]
fn restricts_paths_and_capabilities() {
    let directory = json!(format!("/state/{}", "a".repeat(64)));
    let valid = json!({"Version":VERSION,"Directory":directory,"Bridge":"/state/.api-test","Token":"local","Relay":"/state/.vm-test/stdio"});
    reject_changes(
        valid,
        &[
            ("Version", json!("wrong")),
            ("Directory", json!("/data")),
            ("Directory", json!(format!("/state//{}", "a".repeat(64)))),
            ("HistoryDirectory", json!("/tmp")),
            ("Bridge", json!("/tmp/.api-test")),
            ("Bridge", json!("/state/.api-foo/../.worker.sock")),
            ("Relay", json!("/var/run/docker.sock")),
            ("Relay", json!("/state/.vm-a/../stdio")),
            ("HistoryOnly", json!(true)),
            ("Side", json!(true)),
        ],
    );
    let private = json!({"Version":format!("{VERSION}-tmpfs-v1"),"Temporary":true,"Side":true,"Bridge":"/private-ipc/.api-test","Token":"local"});
    reject_changes(
        private,
        &[
            ("Version", json!(VERSION)),
            ("Side", json!(false)),
            ("HistoryDirectory", directory.clone()),
            ("Bridge", json!("/state/.api-test")),
            ("Relay", json!("/state/.vm-test/stdio")),
            ("MCPServers", json!(["ssh"])),
            ("MCPKey", json!("local")),
            ("Web", json!(1)),
        ],
    );
    let history = json!({"Version":VERSION,"HistoryOnly":true,"Directory":directory});
    reject_changes(
        history,
        &[
            ("Token", json!("local")),
            ("Bridge", json!("/state/.api-test")),
            ("MCPServers", json!(["ssh"])),
        ],
    );
}

#[test]
fn one_retry_budget_per_conversation() {
    let endpoint = "127.0.0.1:12345".parse().unwrap();
    for spec in [
        json!({}),
        json!({"Side":true,"Temporary":true}),
        json!({"Side":true,"Buffered":true}),
    ] {
        let launch = parse(&spec);
        let config = launch.config(endpoint, "");
        assert!(config.contains("request_max_retries = 0\nstream_max_retries = 0\n"));
        assert!(!config.contains("shell_tool = true"));
    }
    let spec = json!({"ModelID":"a\"\n[tools]","Websocket":true,"MCPServers":["github","huggingface","other"]});
    let config = parse(&spec).config(endpoint, "");
    assert!(config.contains("supports_websockets = true"));
    assert!(config.contains("default_tools_approval_mode = \"approve\""));
    assert!(config.contains("[mcp_servers.github.tools.write_repository]"));
    assert!(!config.contains("mcp_servers.other") && !config.contains("\n[tools]"));
}

#[test]
fn launch_preserves_pipelined_rpc_and_limits_header() {
    let (a, mut b) = UnixStream::pair().unwrap();
    b.write_all(b"{}\nfirst rpc\n").unwrap();
    read_launch(&a).unwrap();
    let mut line = [0; 10];
    (&a).read_exact(&mut line).unwrap();
    assert_eq!(&line, b"first rpc\n");
    let send = thread::spawn(move || {
        let _ = b.write_all(&[b' '; 65536]);
    });
    assert!(read_launch(&a).is_err());
    send.join().unwrap();
}

#[test]
fn bridge_shutdown_releases_both_ends() {
    let dir = Scratch::new(false).unwrap();
    let path = format!("{}/test", dir.0);
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let (endpoint, owner) = forward(path).unwrap();
    let mut conn = std::net::TcpStream::connect(endpoint).unwrap();
    let (mut peer, _) = listener.accept().unwrap();
    let timeout = Some(Duration::from_secs(3));
    conn.set_read_timeout(timeout).unwrap();
    peer.set_read_timeout(timeout).unwrap();
    conn.write_all(b"ping").unwrap();
    let mut buf = [0; 4];
    peer.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"ping");
    drop(owner);
    assert_eq!(peer.read(&mut buf).unwrap(), 0);
    assert_eq!(conn.read(&mut buf).unwrap(), 0);
}
