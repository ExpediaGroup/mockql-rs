// Copyright 2026 Expedia, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use rmcp::model::{
  CallToolRequestParams, ClientConfig, ErrorCode, GetSkillRequestParams, PaginatedRequestParams, ProtocolVersion,
  ReadResourceRequestParams, ResourceContents, SkillResources,
};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceError};
use serde_json::{Value, json};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};

const SCHEMA: &str = "type Query { hello: String! myTrips(first: Int = 3): [Trip!]! } type Trip { id: ID! }";

struct HttpServer {
  child: Child,
  stdout: ChildStdout,
  stderr: Lines<BufReader<ChildStderr>>,
  url: String,
}

fn schema_file() -> tempfile::NamedTempFile {
  let schema = tempfile::NamedTempFile::new().unwrap();
  std::fs::write(schema.path(), SCHEMA).unwrap();
  schema
}

async fn spawn_http(args: &[&str]) -> HttpServer {
  let mut child = Command::new(env!("CARGO_BIN_EXE_mockql"))
    .args(["codemode", "http"])
    .args(args)
    .args(["--port", "0"])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true)
    .spawn()
    .unwrap();
  let stdout = child.stdout.take().unwrap();
  let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
  let url = tokio::time::timeout(Duration::from_secs(10), stderr.next_line())
    .await
    .expect("server did not print its bound URL")
    .unwrap()
    .unwrap();
  let port: u16 = url
    .strip_prefix("http://127.0.0.1:")
    .and_then(|rest| rest.strip_suffix("/mcp"))
    .unwrap()
    .parse()
    .unwrap();
  assert_ne!(port, 0);
  HttpServer {
    child,
    stdout,
    stderr,
    url,
  }
}

async fn shutdown(server: HttpServer) {
  shutdown_with(server, "-TERM").await;
}

async fn shutdown_with(mut server: HttpServer, signal: &str) {
  #[cfg(unix)]
  {
    let pid = server.child.id().unwrap().to_string();
    let status = Command::new("kill").args([signal, &pid]).status().await.unwrap();
    assert!(status.success());
    assert!(server.child.wait().await.unwrap().success());
  }
  #[cfg(not(unix))]
  {
    let _ = signal;
    server.child.kill().await.unwrap();
    let _ = server.child.wait().await.unwrap();
  }
  let mut stdout = Vec::new();
  server.stdout.read_to_end(&mut stdout).await.unwrap();
  assert!(
    stdout.is_empty(),
    "unexpected stdout: {}",
    String::from_utf8_lossy(&stdout)
  );
  while let Some(line) = server.stderr.next_line().await.unwrap() {
    assert!(!line.contains("panicked"), "unexpected panic on stderr: {line}");
  }
}

async fn connect(url: &str, version: &ProtocolVersion) -> RunningService<RoleClient, ClientConfig> {
  let transport = StreamableHttpClientTransport::from_config(StreamableHttpClientTransportConfig::with_uri(url));
  let lifecycle = if version >= &ProtocolVersion::NO_INITIALIZE {
    ClientLifecycleMode::Discover {
      preferred_versions: vec![version.clone()],
    }
  } else {
    ClientLifecycleMode::Initialize
  };
  let client = ClientConfig::default()
    .with_protocol_version(version.clone())
    .serve_with_lifecycle(transport, lifecycle)
    .await
    .unwrap();
  assert_eq!(client.peer_info().unwrap().protocol_version, version.clone());
  client
}

fn tool_request(name: &'static str, args: impl IntoIterator<Item = (&'static str, Value)>) -> CallToolRequestParams {
  CallToolRequestParams::new(name).with_arguments(args.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn execute_request(code: &str) -> CallToolRequestParams {
  tool_request("execute", [("code", json!(code))])
}

fn search_request(query: Value) -> CallToolRequestParams {
  tool_request("search", [("query", query)])
}

#[tokio::test]
async fn protocol_versions_serve_identical_codemode_capabilities() {
  tokio::time::timeout(Duration::from_secs(20), async {
    let schema = schema_file();
    let server = spawn_http(&["--schema", schema.path().to_str().unwrap()]).await;
    for version in [ProtocolVersion::V_2025_06_18, ProtocolVersion::V_2026_07_28] {
      let client = connect(&server.url, &version).await;

      let tools = client.list_all_tools().await.unwrap();
      let mut names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
      names.sort_unstable();
      assert_eq!(names, ["execute", "reference", "search"]);

      let reference = client.call_tool(CallToolRequestParams::new("reference")).await.unwrap();
      assert_ne!(reference.is_error, Some(true));
      let text = &reference.content[0].as_text().unwrap().text;
      let (summary, api) = text.split_once('\n').unwrap();
      assert!(summary.contains("Loaded schema: 2 query, 0 mutation, 0 subscription fields"));
      assert!(summary.contains("Execution: offline"));
      assert_eq!(api, mockql_core::codemode::reference());

      let search = client.call_tool(search_request(json!("my trips"))).await.unwrap();
      assert_ne!(search.is_error, Some(true));
      assert!(search.content[0].as_text().unwrap().text.contains("myTrips("));

      let executed = client
        .call_tool(execute_request("get_root_types().query"))
        .await
        .unwrap();
      assert_ne!(executed.is_error, Some(true));
      assert_eq!(executed.structured_content.unwrap()["result"], "Query");

      let info = client.peer_info().unwrap();
      assert_eq!(info.server_info.as_ref().unwrap().name, "mockql");
      assert!(info.capabilities.supports_skills());
      assert!(info.capabilities.resources.is_some());
      assert!(!info.capabilities.supports_directory_read());

      let uri = "skill://codemode/SKILL.md";
      let skill = client.get_skill(GetSkillRequestParams::new(uri)).await.unwrap().skill;
      assert_eq!(skill.uri, uri);
      assert_eq!(skill.name(), "codemode");
      assert!(!skill.frontmatter.description.trim().is_empty());
      skill.validate().unwrap();
      let skills = client.list_all_skills().await.unwrap();
      assert_eq!(skills.as_slice(), std::slice::from_ref(&skill));

      let resources = client.list_all_resources().await.unwrap();
      let [resource] = resources.as_slice() else {
        panic!("expected only SKILL.md")
      };
      assert_eq!(resource.uri, skill.uri);
      assert_eq!(resource.name, skill.name());
      assert_eq!(resource.mime_type.as_deref(), Some("text/markdown"));
      assert_eq!(resource.description.as_ref(), Some(&skill.frontmatter.description));
      let result = client
        .read_resource(ReadResourceRequestParams::new(&skill.uri))
        .await
        .unwrap();
      assert_eq!(result.contents.len(), 1);
      let ResourceContents::TextResourceContents {
        uri, text, mime_type, ..
      } = &result.contents[0]
      else {
        panic!("expected a Markdown resource")
      };
      assert_eq!(uri, &skill.uri);
      assert_eq!(mime_type, &resource.mime_type);
      assert_eq!(text, include_str!("../skills/codemode/SKILL.md"));
      assert_eq!(resource.size, Some(text.len() as u64));
      let SkillResources::Files(files) = &skill.resources else {
        panic!("expected a static manifest")
      };
      assert_eq!(files.len(), 1);
      files[0].verify(text.as_bytes()).unwrap();

      let unknown = "skill://unknown/SKILL.md";
      let cursor = PaginatedRequestParams::default().with_cursor(Some("unknown".into()));
      if version == ProtocolVersion::V_2026_07_28 {
        for error in [
          client.get_skill(GetSkillRequestParams::new(unknown)).await.unwrap_err(),
          client
            .read_resource(ReadResourceRequestParams::new(unknown))
            .await
            .unwrap_err(),
          client.list_skills(Some(cursor.clone())).await.unwrap_err(),
          client.list_resources(Some(cursor)).await.unwrap_err(),
        ] {
          assert!(
            matches!(&error, ServiceError::McpError(e) if e.code == ErrorCode::INVALID_PARAMS),
            "{error}"
          );
        }
      } else {
        let error = client
          .read_resource(ReadResourceRequestParams::new(unknown))
          .await
          .unwrap_err();
        assert!(
          matches!(&error, ServiceError::McpError(e) if e.code == ErrorCode::RESOURCE_NOT_FOUND),
          "{error}"
        );
      }

      client.cancel().await.unwrap();
    }
    shutdown(server).await;
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn lazy_schema_load_retries_and_caches_across_clients() {
  tokio::time::timeout(Duration::from_secs(20), async {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("schema.graphql");
    let server = spawn_http(&["--schema", path.to_str().unwrap()]).await;
    let client = connect(&server.url, &ProtocolVersion::V_2025_06_18).await;

    assert_eq!(client.list_all_tools().await.unwrap().len(), 3);
    let missing = client
      .call_tool(execute_request("get_root_types().query"))
      .await
      .unwrap();
    assert_eq!(missing.is_error, Some(true));
    assert!(
      missing.structured_content.unwrap()["error"]
        .as_str()
        .unwrap()
        .starts_with("Schema load failed")
    );
    let reference = client.call_tool(CallToolRequestParams::new("reference")).await.unwrap();
    assert_eq!(reference.is_error, Some(true));
    assert!(
      reference.content[0]
        .as_text()
        .unwrap()
        .text
        .starts_with("Schema load failed")
    );

    std::fs::write(&path, "type Query { hello: String }").unwrap();
    let loaded = client
      .call_tool(execute_request("get_root_types().query"))
      .await
      .unwrap();
    assert_eq!(loaded.structured_content.unwrap()["result"], "Query");

    std::fs::remove_file(&path).unwrap();
    let second = connect(&server.url, &ProtocolVersion::V_2026_07_28).await;
    let reused = second
      .call_tool(execute_request("get_root_types().query"))
      .await
      .unwrap();
    assert_eq!(reused.structured_content.unwrap()["result"], "Query");

    client.cancel().await.unwrap();
    second.cancel().await.unwrap();
    shutdown(server).await;
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn concurrent_clients_share_schema_but_isolate_scripts() {
  tokio::time::timeout(Duration::from_secs(20), async {
    let schema = schema_file();
    let server = spawn_http(&["--schema", schema.path().to_str().unwrap()]).await;
    let (a, b, c) = tokio::join!(
      connect(&server.url, &ProtocolVersion::V_2025_06_18),
      connect(&server.url, &ProtocolVersion::V_2025_06_18),
      connect(&server.url, &ProtocolVersion::V_2026_07_28),
    );

    let first = a
      .call_tool(execute_request(r#"let x = 1; print("a"); x"#))
      .await
      .unwrap();
    assert_eq!(first.structured_content.unwrap(), json!({"result": 1, "logs": ["a"]}));

    let (isolated, searched, (executed, reference)) = tokio::join!(
      async { b.call_tool(execute_request(r#"print("b"); x"#)).await.unwrap() },
      async { a.call_tool(search_request(json!("my trips"))).await.unwrap() },
      async {
        let executed = c.call_tool(execute_request("get_root_types().query")).await.unwrap();
        let reference = c.call_tool(CallToolRequestParams::new("reference")).await.unwrap();
        (executed, reference)
      },
    );
    assert_eq!(isolated.is_error, Some(true));
    assert_eq!(isolated.structured_content.unwrap()["logs"], json!(["b"]));
    assert!(searched.content[0].as_text().unwrap().text.contains("myTrips("));
    assert_eq!(executed.structured_content.unwrap()["result"], "Query");
    let reference = &reference.content[0].as_text().unwrap().text;
    assert!(reference.contains("Loaded schema: 2 query, 0 mutation, 0 subscription fields"));

    a.cancel().await.unwrap();
    b.cancel().await.unwrap();
    c.cancel().await.unwrap();
    shutdown(server).await;
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn live_mode_over_http_sends_headers_and_controls_mutations() {
  use apollo_compiler::{ExecutableDocument, Schema, introspection, validation::Valid};
  use axum::{Json, Router, http::HeaderMap, routing::post};

  async fn graphql(headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, axum::http::StatusCode> {
    assert_eq!(headers["x-client"], "codemode");
    let source = body["query"].as_str().unwrap();
    if source.contains("__schema") {
      let schema = Schema::parse_and_validate(
        "type Query { echo(n: Int!): Int } type Mutation { reset: Boolean } type Subscription { event: String }",
        "test.graphql",
      )
      .unwrap();
      let doc = match ExecutableDocument::parse_and_validate(&schema, source, "introspection.graphql") {
        Ok(doc) => doc,
        Err(err) => return Ok(Json(json!({"errors": [{"message": err.to_string()}]}))),
      };
      let result = introspection::partial_execute(
        &schema,
        &schema.implementers_map(),
        &doc,
        doc.operations.get(None).unwrap(),
        &Valid::assume_valid(Default::default()),
      )
      .unwrap();
      return Ok(Json(json!(result)));
    }
    if body["operationName"] == "Reset" {
      return Ok(Json(json!({"data": {"reset": true}})));
    }
    Ok(Json(json!({"data": {"echo": body["variables"]["n"]}})))
  }

  tokio::time::timeout(Duration::from_secs(20), async {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/graphql", listener.local_addr().unwrap());
    tokio::spawn(async move {
      axum::serve(listener, Router::new().route("/graphql", post(graphql)))
        .await
        .unwrap()
    });

    for allow_mutations in [false, true] {
      let mut args = vec!["--graphql-url", url.as_str(), "--header", "x-client:codemode"];
      if allow_mutations {
        args.push("--allow-mutations");
      }
      let server = spawn_http(&args).await;
      let client = connect(&server.url, &ProtocolVersion::V_2025_06_18).await;

      let reference = client.call_tool(CallToolRequestParams::new("reference")).await.unwrap();
      let summary = reference.content[0].as_text().unwrap().text.lines().next().unwrap().to_owned();
      let mode = if allow_mutations {
        "live queries and mutations"
      } else {
        "live queries only"
      };
      assert!(summary.contains(mode), "{summary}");

      let query = r#"execute_operation(#{query:`query Echo($n: Int!) { echo(n: $n) }`, variables: #{n: 7}, operationName: "Echo"})"#;
      let result = client.call_tool(execute_request(query)).await.unwrap();
      assert_ne!(result.is_error, Some(true));
      assert_eq!(result.structured_content.unwrap()["result"]["data"]["echo"], 7);

      let mutation = r#"execute_operation(#{query:`mutation Reset { reset }`, operationName: "Reset"})"#;
      let result = client.call_tool(execute_request(mutation)).await.unwrap();
      assert_eq!(result.is_error.unwrap_or(false), !allow_mutations);
      let payload = result.structured_content.unwrap();
      if allow_mutations {
        assert_eq!(payload["result"]["data"]["reset"], true, "{payload}");
      } else {
        assert!(
          payload["error"].as_str().unwrap().contains("Mutations are disabled"),
          "{payload}"
        );
      }

      client.cancel().await.unwrap();
      shutdown(server).await;
    }
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn http_enforces_host_and_route_boundaries_and_shuts_down_cleanly() {
  tokio::time::timeout(Duration::from_secs(20), async {
    let schema = schema_file();
    let server = spawn_http(&["--schema", schema.path().to_str().unwrap()]).await;
    let base = server.url.strip_suffix("/mcp").unwrap().to_owned();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let initialize = json!({
      "jsonrpc": "2.0",
      "id": 1,
      "method": "initialize",
      "params": {
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": {"name": "raw-test", "version": "0"}
      }
    });

    let forbidden = http
      .post(&server.url)
      .header(reqwest::header::HOST, "evil.example")
      .header(reqwest::header::ACCEPT, "application/json, text/event-stream")
      .json(&initialize)
      .send()
      .await
      .unwrap();
    assert_eq!(forbidden.status(), reqwest::StatusCode::FORBIDDEN);

    let allowed = http
      .post(&server.url)
      .header(reqwest::header::ORIGIN, "http://example.com")
      .header(reqwest::header::ACCEPT, "application/json, text/event-stream")
      .json(&initialize)
      .send()
      .await
      .unwrap();
    assert_eq!(allowed.status(), reqwest::StatusCode::OK);
    assert!(allowed.headers().get("mcp-session-id").is_none());

    for response in [
      http.get(format!("{base}/mcp")).send().await.unwrap(),
      http.delete(format!("{base}/mcp")).send().await.unwrap(),
    ] {
      assert_eq!(response.status(), reqwest::StatusCode::METHOD_NOT_ALLOWED);
    }
    for response in [
      http.get(format!("{base}/health")).send().await.unwrap(),
      http.get(format!("{base}/sse")).send().await.unwrap(),
      http.post(format!("{base}/message")).send().await.unwrap(),
    ] {
      assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
    }

    shutdown(server).await;

    let server = spawn_http(&["--schema", schema.path().to_str().unwrap()]).await;
    shutdown_with(server, "-INT").await;
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn stalled_http_request_does_not_block_shutdown() {
  use tokio::io::AsyncWriteExt;
  use tokio::net::TcpStream;

  tokio::time::timeout(Duration::from_secs(15), async {
    let schema = schema_file();
    let server = spawn_http(&["--schema", schema.path().to_str().unwrap()]).await;
    let addr = server
      .url
      .strip_prefix("http://")
      .and_then(|rest| rest.strip_suffix("/mcp"))
      .unwrap();
    let mut stalled = TcpStream::connect(addr).await.unwrap();
    stalled
      .write_all(
        b"POST /mcp HTTP/1.1\r\n\
          Host: 127.0.0.1\r\n\
          Accept: application/json, text/event-stream\r\n\
          Content-Type: application/json\r\n\
          Expect: 100-continue\r\n\
          Content-Length: 500\r\n\r\n",
      )
      .await
      .unwrap();
    stalled.flush().await.unwrap();

    let mut head = [0u8; 64];
    let n = stalled.read(&mut head).await.unwrap();
    let head = std::str::from_utf8(&head[..n]).unwrap();
    assert!(head.starts_with("HTTP/1.1 100 Continue"), "{head}");

    stalled.write_all(b"{").await.unwrap();
    stalled.flush().await.unwrap();
    let mut probe = [0u8; 16];
    assert!(
      tokio::time::timeout(Duration::from_millis(100), stalled.read(&mut probe))
        .await
        .is_err(),
      "expected server to remain waiting for the remaining request body"
    );

    shutdown(server).await;
    drop(stalled);
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn shutdown_cancels_in_flight_http_request() {
  tokio::time::timeout(Duration::from_secs(15), async {
    let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let graphql_url = format!("http://{}/graphql", upstream.local_addr().unwrap());
    let server = spawn_http(&["--graphql-url", &graphql_url]).await;
    let url = server.url.clone();

    let in_flight = tokio::spawn(async move {
      let client = connect(&url, &ProtocolVersion::V_2025_06_18).await;
      let _ = client.call_tool(CallToolRequestParams::new("reference")).await;
    });
    let _accepted = upstream.accept().await.unwrap();

    shutdown(server).await;
    let _ = in_flight.await;
  })
  .await
  .unwrap();
}
