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

use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::json;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[tokio::test]
async fn stdio_server_reuses_schema_but_isolates_scripts() {
  tokio::time::timeout(Duration::from_secs(15), async {
    let schema = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
      schema.path(),
      "type Query { hello: String! myTrips(first: Int = 3): [Trip!]! } type Trip { id: ID! }",
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mockql"))
      .args(["codemode", "--schema"])
      .arg(schema.path())
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .kill_on_drop(true)
      .spawn()
      .unwrap();
    let client = ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap())).await.unwrap();
    schema.close().unwrap();

    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 2);
    let tool = tools.iter().find(|t| t.name == "execute").unwrap();
    assert_eq!(tool.annotations.as_ref().unwrap().open_world_hint, Some(false));
    let execute = |code: &str| {
      CallToolRequestParams::new("execute").with_arguments([("code".into(), json!(code))].into_iter().collect())
    };
    // A client with only tools/list can run the example without calling search first.
    let description = tool.description.as_deref().unwrap();
    let example = description
      .lines()
      .find(|line| line.starts_with("get_root_fields_by_pattern"))
      .unwrap();
    let answer = client.call_tool(execute(example)).await.unwrap();
    assert_eq!(
      answer.structured_content.unwrap()["result"],
      json!([["myTrips(first: Int = 3): [Trip!]!", ["id: ID!"]]])
    );
    let reference = client.call_tool(CallToolRequestParams::new("search")).await.unwrap();
    let text = &reference.content[0].as_text().unwrap().text;
    assert!(text.contains("2 query, 0 mutation, 0 subscription fields"));
    assert!(text.contains("get_type(name)"));
    assert!(text.contains("search_schema(query, options)"));
    let local = client
      .call_tool(execute(r#"search_schema(["journey", "my trips"], #{kinds:["field"]})"#))
      .await
      .unwrap();
    let value = local.structured_content.unwrap();
    assert_eq!(
      value["result"][0],
      json!({"coordinate":"Query.myTrips","kind":"field","signature":"myTrips(first: Int = 3): [Trip!]!"})
    );
    assert!(text.contains("come from Apollo, not the upstream server"));
    assert!(text.contains("scalar|object|interface|union|enum|input_object"));

    let large = client
      .call_tool(execute(r#"let s = "x"; for i in 0..15 { s += s; } s"#))
      .await
      .unwrap();
    assert_eq!(large.is_error, Some(true));
    assert!(large.content[0].as_text().unwrap().text.contains(".extract(0, 10)"));
    assert!(large.structured_content.unwrap().to_string().len() < 512);
    let first = client
      .call_tool(execute(r#"let x = 1; print("first"); x"#))
      .await
      .unwrap();
    assert_eq!(
      first.structured_content.unwrap(),
      json!({"result": 1, "logs": ["first"]})
    );
    let failed = client.call_tool(execute(r#"print("second"); x"#)).await.unwrap();
    assert_eq!(failed.is_error, Some(true));
    assert_eq!(failed.structured_content.unwrap()["logs"], json!(["second"]));
    let last = client
      .call_tool(execute(r#"get_fields(get_type("Query"))[0].name"#))
      .await
      .unwrap();
    assert_eq!(last.structured_content.unwrap(), json!({"result": "hello", "logs": []}));
    for (code, error) in [
      ("42", false),
      ("missing", true),
      (r#"let s = "x"; for i in 0..15 { s += s; } s"#, true),
    ] {
      let args = [("code".into(), json!(code)), ("text_only".into(), json!(true))];
      let reply = client
        .call_tool(CallToolRequestParams::new("execute").with_arguments(args.into_iter().collect()))
        .await
        .unwrap();
      assert!(reply.structured_content.is_none());
      assert_eq!(reply.is_error.unwrap_or(false), error);
      let payload: serde_json::Value = serde_json::from_str(&reply.content[0].as_text().unwrap().text).unwrap();
      assert_eq!(payload["logs"], json!([]));
      if error {
        assert!(payload["error"].is_string());
      } else {
        assert_eq!(payload["result"], 42);
      }
    }
    client.cancel().await.unwrap();
    assert!(child.wait().await.unwrap().success());
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn codemode_keeps_discovery_local() {
  let help = Command::new(env!("CARGO_BIN_EXE_mockql"))
    .args(["codemode", "--help"])
    .output()
    .await
    .unwrap();
  assert!(help.status.success());
  let text = String::from_utf8(help.stdout).unwrap();
  assert!(text.contains("search_schema(query)"));
  assert!(!text.contains("--semantic-search"));
}
