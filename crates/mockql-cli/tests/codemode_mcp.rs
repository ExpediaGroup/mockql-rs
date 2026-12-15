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
use rmcp::{ClientLifecycleMode, ClientServiceExt, Peer, RoleClient, ServiceError};
use serde_json::json;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

async fn with_server(version: ProtocolVersion, check: impl AsyncFnOnce(&Peer<RoleClient>)) {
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
    let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let lifecycle = if version >= ProtocolVersion::NO_INITIALIZE {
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
    assert_eq!(client.peer_info().unwrap().protocol_version, version);
    schema.close().unwrap();

    check(&client).await;

    client.cancel().await.unwrap();
    assert!(child.wait().await.unwrap().success());
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn serves_the_embedded_codemode_skill_and_its_manifest() {
  with_server(ProtocolVersion::V_2026_07_28, async |client| {
    let info = client.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().unwrap().name, "mockql");
    assert!(info.capabilities.supports_skills());
    assert!(info.capabilities.resources.is_some());
    assert!(!info.capabilities.supports_directory_read());

    // Hosts can load a skill by URI without listing it first.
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
  })
  .await;
}

#[tokio::test]
async fn rejects_unknown_skill_and_resource_uris_and_cursors() {
  with_server(ProtocolVersion::V_2026_07_28, async |client| {
    let unknown = "skill://unknown/SKILL.md";
    let cursor = PaginatedRequestParams::default().with_cursor(Some("unknown".into()));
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
  })
  .await;
}

#[tokio::test]
async fn legacy_clients_get_resource_not_found_for_unknown_uris() {
  with_server(ProtocolVersion::V_2025_06_18, async |client| {
    let error = client
      .read_resource(ReadResourceRequestParams::new("skill://unknown/SKILL.md"))
      .await
      .unwrap_err();
    assert!(
      matches!(&error, ServiceError::McpError(e) if e.code == ErrorCode::RESOURCE_NOT_FOUND),
      "{error}"
    );
  })
  .await;
}

#[tokio::test]
async fn stdio_server_reuses_schema_but_isolates_scripts() {
  with_server(ProtocolVersion::V_2025_06_18, async |client| {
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
  })
  .await;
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
