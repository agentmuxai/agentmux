// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A client for the local server reaches it directly, whatever proxy the environment names. The environment is read when a
//! client is built, so the check runs in a child process (this test binary again, one test, the variables set).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

/// Set in the child's environment: the address of the server the request is for.
const CHILD: &str = "AGENTMUX_LOCAL_HTTP_PROXY_TEST";

/// Answers every request on a loopback port with `answer`.
fn answering(answer: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(mut sock) = sock else { return };
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).as_bytes());
        }
    });
    addr
}

#[test]
fn a_proxy_in_the_environment_is_never_used() {
    let (server, proxy) = (answering("server"), answering("proxy"));
    let name = format!("{}::child_behind_a_proxy", module_path!().split_once("::").map_or("", |(_, rest)| rest));
    for var in ["HTTP_PROXY", "ALL_PROXY"] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args([name.as_str(), "--exact", "--test-threads=1"]).env(CHILD, server.to_string());
        for other in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "NO_PROXY", "no_proxy", "REQUEST_METHOD"] {
            child.env_remove(other);
        }
        let out = child.env(var, format!("http://{proxy}")).output().unwrap();
        let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{var}: the child test {name} failed:\n{text}");
        assert!(text.contains("1 passed"), "{var}: the child test {name} did not run:\n{text}");
    }
}

/// The child of `a_proxy_in_the_environment_is_never_used`; passes at once when run on its own.
#[test]
fn child_behind_a_proxy() {
    let Ok(server) = std::env::var(CHILD) else { return };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        for client in [super::client(), super::builder().timeout(Duration::from_secs(5)).build().unwrap()] {
            let body = client.get(format!("http://{server}/")).send().await.unwrap().text().await.unwrap();
            assert_eq!(body, "server", "the request for the local server went to the proxy");
        }
    });
}
