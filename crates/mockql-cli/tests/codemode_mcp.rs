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
  let schema = tempfile::NamedTempFile::new().unwrap();
  std::fs::write(
    schema.path(),
    "type Query { hello: String! myTrips(first: Int = 3): [Trip!]! } type Trip { id: ID! }",
  )
  .unwrap();
  let path = schema.path().to_owned();
  with_args(version, &["--schema", path.to_str().unwrap()], check).await;
  schema.close().unwrap();
}

#[tokio::test]
async fn loads_the_schema_on_first_call_and_retries_failed_loads() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("schema.graphql");
  let execute = CallToolRequestParams::new("execute")
    .with_arguments([("code".into(), json!("get_root_types().query"))].into_iter().collect());
  with_args(
    ProtocolVersion::V_2025_06_18,
    &["--schema", path.to_str().unwrap()],
    async |client| {
      // The handshake and tools/list succeed before the schema exists.
      assert_eq!(client.list_all_tools().await.unwrap().len(), 3);
      let missing = client.call_tool(execute.clone()).await.unwrap();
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
      let loaded = client.call_tool(execute.clone()).await.unwrap();
      assert_eq!(loaded.structured_content.unwrap()["result"], "Query");

      // Later calls reuse the loaded schema.
      std::fs::remove_file(&path).unwrap();
      let reused = client.call_tool(execute).await.unwrap();
      assert_eq!(reused.structured_content.unwrap()["result"], "Query");
    },
  )
  .await;
}

async fn with_args(version: ProtocolVersion, args: &[&str], check: impl AsyncFnOnce(&Peer<RoleClient>)) {
  tokio::time::timeout(Duration::from_secs(15), async {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mockql"))
      .arg("codemode")
      .args(args)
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
async fn reference_takes_no_arguments_and_returns_plain_text() {
  with_server(ProtocolVersion::V_2025_06_18, async |client| {
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "reference").unwrap();
    assert_eq!(tool.input_schema["type"], "object");
    assert_eq!(tool.input_schema["properties"], json!({}));
    assert_eq!(tool.input_schema["additionalProperties"], false);

    let reference = client
      .call_tool(CallToolRequestParams::new("reference").with_arguments(Default::default()))
      .await
      .unwrap();
    assert_ne!(reference.is_error, Some(true));
    assert!(reference.structured_content.is_none());
    assert_eq!(reference.content.len(), 1);
    let text = &reference.content[0].as_text().unwrap().text;
    let (summary, api) = text.split_once('\n').unwrap();
    assert!(summary.starts_with("Loaded schema: 2 query, 0 mutation, 0 subscription fields"));
    assert!(summary.contains("Execution: offline"));
    assert_eq!(api, mockql_core::codemode::reference());

    let unexpected = CallToolRequestParams::new("reference")
      .with_arguments([("query".into(), json!("my trips"))].into_iter().collect());
    assert_eq!(client.call_tool(unexpected).await.unwrap().is_error, Some(true));
  })
  .await;
}

#[tokio::test]
async fn search_requires_a_query_and_returns_a_schema_slice() {
  with_server(ProtocolVersion::V_2025_06_18, async |client| {
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "search").unwrap();
    assert_eq!(tool.input_schema["required"], json!(["query"]));
    assert_eq!(
      tool.input_schema["properties"]["query"]["anyOf"],
      json!([{"type": "string"}, {"type": "array", "items": {"type": "string"}}])
    );
    assert_eq!(tool.input_schema["additionalProperties"], false);
    for request in [
      CallToolRequestParams::new("search"),
      CallToolRequestParams::new("search").with_arguments(Default::default()),
    ] {
      assert_eq!(client.call_tool(request).await.unwrap().is_error, Some(true));
    }

    let search = |query: &str| {
      CallToolRequestParams::new("search").with_arguments([("query".into(), json!(query))].into_iter().collect())
    };

    let request = CallToolRequestParams::new("execute").with_arguments(
      [("code".into(), json!(r#"slice_schema("my trips")"#))]
        .into_iter()
        .collect(),
    );
    let expected = client.call_tool(request).await.unwrap().structured_content.unwrap();
    let slice = client.call_tool(search("my trips")).await.unwrap();
    assert_ne!(slice.is_error, Some(true));
    assert!(slice.structured_content.is_none());
    assert_eq!(slice.content.len(), 1);
    let text = &slice.content[0].as_text().unwrap().text;
    let guidance = text.strip_prefix(expected["result"].as_str().unwrap()).unwrap();
    assert!(text.contains("myTrips("));
    assert!(!guidance.trim().is_empty());
    assert!(guidance.trim().lines().all(|line| line.starts_with('#')));
    let missing = client.call_tool(search("zzzzz xxxxx")).await.unwrap();
    let hint = &missing.content[0].as_text().unwrap().text;
    assert!(hint.contains("No matching query path"));
    let code = hint.lines().last().unwrap().strip_prefix("# ").unwrap();
    let browse =
      CallToolRequestParams::new("execute").with_arguments([("code".into(), json!(code))].into_iter().collect());
    let fields = client.call_tool(browse).await.unwrap().structured_content.unwrap();
    assert!(fields["result"].as_array().unwrap().contains(&json!("myTrips")));

    let batch = CallToolRequestParams::new("search")
      .with_arguments([("query".into(), json!(["hello", "my trips"]))].into_iter().collect());
    let batch = client.call_tool(batch).await.unwrap();
    let text = &batch.content[0].as_text().unwrap().text;
    assert!(text.contains("hello:") && text.contains("myTrips("), "{text}");

    let literal = client
      .call_tool(search(r#"my trips"); throw "injected"; //"#))
      .await
      .unwrap();
    assert_ne!(literal.is_error, Some(true));
    assert!(literal.content[0].as_text().unwrap().text.contains("myTrips("));
    for invalid in ["   ", &"é".repeat(251)] {
      let reply = client.call_tool(search(invalid)).await.unwrap();
      assert_eq!(reply.is_error, Some(true));
      assert!(reply.content[0].as_text().unwrap().text.contains("500 UTF-8 bytes"));
    }
    for (name, value) in [
      ("query", json!(null)),
      ("query", json!(123)),
      ("query", json!([])),
      ("query", json!(["a", "b", "c", "d", "e"])),
      ("query", json!(["hello", 123])),
      ("code", json!("42")),
    ] {
      let request = CallToolRequestParams::new("search").with_arguments([(name.into(), value)].into_iter().collect());
      let reply = client.call_tool(request).await.unwrap();
      assert_eq!(reply.is_error, Some(true));
    }
  })
  .await;
}

#[tokio::test]
async fn stdio_server_reuses_schema_but_isolates_scripts() {
  with_server(ProtocolVersion::V_2025_06_18, async |client| {
    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
    names.sort_unstable();
    assert_eq!(names, ["execute", "reference", "search"]);
    let tool = tools.iter().find(|t| t.name == "execute").unwrap();
    assert_eq!(tool.annotations.as_ref().unwrap().open_world_hint, Some(false));
    let execute = |code: &str| {
      CallToolRequestParams::new("execute").with_arguments([("code".into(), json!(code))].into_iter().collect())
    };
    let offline = client
      .call_tool(execute(r#"execute_operation(#{query:"{hello}"})"#))
      .await
      .unwrap();
    assert!(
      offline.structured_content.unwrap()["error"]
        .as_str()
        .unwrap()
        .contains("not configured")
    );
    // A client with only tools/list can run the example without calling reference first.
    let description = tool.description.as_deref().unwrap();
    assert!(description.contains("Offline schema only"));
    assert!(description.contains(r#"draft_query("{ product { title } }")"#));
    assert!(!description.contains("execute_operation("));
    assert!(description.contains("inspect_schema("));
    assert!(description.contains(".fields items are strings"));
    assert!(description.contains("fuzzy: true"));
    let examples = description
      .lines()
      .find(|line| line.starts_with("query_examples("))
      .unwrap();
    let drafts = client
      .call_tool(execute(&examples.replace("orders status total", "myTrips first id")))
      .await
      .unwrap();
    let drafts = drafts.structured_content.unwrap();
    assert_eq!(drafts["result"][0]["coordinate"], "Trip.id");
    let query = drafts["result"][0]["query"].as_str().unwrap();
    assert!(query.contains("myTrips(first:") && query.contains("{ id }"), "{query}");
    let ranked = description
      .lines()
      .find(|line| line.starts_with("search_schema("))
      .unwrap();
    let ranked = client
      .call_tool(execute(&ranked.replace("film characters", "my trips")))
      .await
      .unwrap();
    assert_eq!(
      ranked.structured_content.unwrap()["result"][0],
      json!(["Query.myTrips", "myTrips(first: Int = 3): [Trip!]!"])
    );
    let example = description
      .lines()
      .find(|line| line.starts_with("slice_schema("))
      .unwrap()
      .replace("film characters", "my trips");
    let slice = client.call_tool(execute(&example)).await.unwrap();
    let slice = slice.structured_content.unwrap()["result"].to_string();
    assert!(slice.contains("myTrips(first:Int = 3):[Trip!]!"), "{slice}");
    let reference = client.call_tool(CallToolRequestParams::new("reference")).await.unwrap();
    let text = &reference.content[0].as_text().unwrap().text;
    assert!(text.contains("2 query, 0 mutation, 0 subscription fields"));
    assert!(text.contains("get_type(name: String) -> ExtendedType"));
    assert!(text.contains("get_fields(name: String) -> [FieldDefinition]"));
    assert!(text.contains("get_fields(t: ExtendedType) -> [FieldDefinition]"));
    assert!(text.contains("RootField {"));
    assert!(text.contains("map(roots: RootFields, mapper: Fn) -> [Dynamic]"));
    assert!(text.contains("search_schema(query: String|[String]) -> [SearchResult]"));
    assert!(text.contains("search_schema(query: String|[String], options: Map) -> [SearchResult]"));
    let local = client
      .call_tool(execute(r#"search_schema("journey my trips", #{kinds:["field"]})"#))
      .await
      .unwrap();
    let value = local.structured_content.unwrap();
    assert_eq!(
      value["result"][0],
      json!({"coordinate":"Query.myTrips","kind":"field","signature":"myTrips(first: Int = 3): [Trip!]!"})
    );
    assert!(text.contains("come from Apollo, not the upstream server"));
    assert!(text.contains("scalar|object|interface|union|enum|input_object"));

    let previous_limit = client
      .call_tool(execute(r#"let s = "x"; for i in 0..15 { s += s; } s"#))
      .await
      .unwrap();
    assert_eq!(
      previous_limit.structured_content.unwrap()["result"]
        .as_str()
        .unwrap()
        .len(),
      32 * 1024
    );
    let large = client
      .call_tool(execute(r#"let s = "x"; for i in 0..16 { s += s; } s"#))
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
      (r#"let s = "x"; for i in 0..16 { s += s; } s"#, true),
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
async fn discovery_helpers_compose_over_stdio() {
  with_server(ProtocolVersion::V_2026_07_28, async |client| {
    let reference = client.call_tool(CallToolRequestParams::new("reference")).await.unwrap();
    let text = &reference.content[0].as_text().unwrap().text;
    for signature in [
      "get_fields_by_pattern(name: String, pattern: String) -> [FieldDefinition]",
      "describe_type(name: String, options: Map) -> Map",
      "find_references(name: String, options: Map) -> Map",
      "draft_query(source: String) -> String",
      "query_examples(intent: String|[String]) -> [Map]",
      "follow_fields(from: String, steps: [String]) -> Map",
      "find_paths(from: String, to: String, options: Map) -> [Map]",
    ] {
      assert!(text.contains(signature), "Rhai reference is missing {signature}");
    }
    assert!(text.contains("on: \"OwnerType\""), "missing on option");
    assert!(text.contains("slice_schema("));

    let run = async |code: &str| {
      let request =
        CallToolRequestParams::new("execute").with_arguments([("code".into(), json!(code))].into_iter().collect());
      let reply = client.call_tool(request).await.unwrap();
      assert_ne!(reply.is_error, Some(true));
      reply.structured_content.unwrap()["result"].clone()
    };
    let code = r#"
      let field = get_fields_by_pattern("Query", "trip")[0];
      let trip = describe_type("Trip", #{limit: 1});
      let hit = search_schema("trips", #{on: "Query", limit: 1})[0];
      let refs = find_references("Trip", #{kinds: ["field"]});
      #{
        excerpt: slice_schema(["my trips", "trip id"], #{max_bytes: 256}),
        field: [field.signature, field.type.named_type],
        trip: [trip.name, trip.kind, trip.fields],
        hit: [hit.coordinate, hit.signature],
        hit_type: type_of(hit),
        refs: [refs.total, refs.truncated, refs.items.map(|r| [r.coordinate, r.definition.type.named_type])],
        ref_type: type_of(refs.items[0]),
        drafted: draft_query("{ myTrips }"),
        followed: follow_fields("Query", [field.name, "id"]),
        paths: find_paths("Query", "Trip.id", #{limit: 1})
      }
    "#;
    let result = run(code).await;
    let excerpt = result["excerpt"].as_str().unwrap();
    assert!(excerpt.len() <= 256);
    assert!(excerpt.contains("myTrips(first:Int = 3):[Trip!]!"));
    assert!(excerpt.contains("id:ID!"));
    assert_eq!(result["field"], json!(["myTrips(first: Int = 3): [Trip!]!", "Trip"]));
    assert_eq!(result["trip"], json!(["Trip", "object", ["id: ID!"]]));
    assert_eq!(result["hit"][0], json!("Query.myTrips"));
    assert_eq!(result["hit"][1], json!("myTrips(first: Int = 3): [Trip!]!"));
    assert_eq!(result["hit_type"], json!("SearchResult"));
    assert_eq!(result["refs"], json!([1, false, [["Query.myTrips", "Trip"]]]));
    assert_eq!(result["ref_type"], json!("Reference"));
    assert_eq!(result["drafted"], json!("{ myTrips { __typename } }"));
    assert_eq!(result["followed"]["from"], json!("Query"));
    assert_eq!(result["followed"]["to"], json!("ID"));
    assert_eq!(result["followed"]["depth"], json!(2));
    assert_eq!(result["followed"]["steps"][0]["coordinate"], json!("Query.myTrips"));
    assert_eq!(result["followed"]["steps"][1]["coordinate"], json!("Trip.id"));
    assert_eq!(result["followed"]["required_arguments"], json!([]));
    assert_eq!(result["paths"].as_array().unwrap().len(), 1);
    assert_eq!(result["paths"][0], result["followed"]);
  })
  .await;
}

#[tokio::test]
async fn codemode_executes_validated_operations_at_the_introspection_endpoint() {
  use apollo_compiler::{ExecutableDocument, Schema, introspection, validation::Valid};
  use axum::{Json, Router, http::HeaderMap, routing::post};
  use serde_json::Value;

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
        Err(err) => return Ok(Json(json!({"errors":[{"message":err.to_string()}]}))),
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
      return Ok(Json(json!({"data":{"reset":true}})));
    }
    if source == "{echo(n:0)}" {
      return Err(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(Json(
      json!({"data":{"echo":body["variables"]["n"]}, "errors":[{"message":"partial"}], "extensions":{"op":body["operationName"]}}),
    ))
  }

  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let url = format!("http://{}/graphql", listener.local_addr().unwrap());
  tokio::spawn(async move {
    axum::serve(listener, Router::new().route("/graphql", post(graphql)))
      .await
      .unwrap()
  });
  let mut args = vec!["--graphql-url", &url, "--header", "x-client:codemode"];
  for mutations in [false, true] {
    if mutations {
      args.push("--allow-mutations");
    }
    with_args(ProtocolVersion::V_2025_06_18, &args, async |client| {
      let tools = client.list_all_tools().await.unwrap();
      for name in ["reference", "search"] {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        let hints = tool.annotations.as_ref().unwrap();
        assert_eq!(hints.read_only_hint, Some(true));
        assert_eq!(hints.open_world_hint, Some(false));
      }
      let reference = client.call_tool(CallToolRequestParams::new("reference")).await.unwrap();
      let summary = reference.content[0].as_text().unwrap().text.lines().next().unwrap();
      let mode = if mutations {
        "live queries and mutations"
      } else {
        "live queries only"
      };
      assert!(summary.contains(mode), "{summary}");
      let execute = tools.iter().find(|t| t.name == "execute").unwrap();
      let description = execute.description.as_deref().unwrap();
      assert!(description.contains("execute_operation("));
      assert_eq!(description.contains("queries only"), !mutations);
      let hints = execute.annotations.as_ref().unwrap();
      assert_eq!(hints.open_world_hint, Some(true));
      assert_eq!(hints.read_only_hint, Some(!mutations));
      let run = async |code: &str| {
        let request =
          CallToolRequestParams::new("execute").with_arguments([("code".into(), json!(code))].into_iter().collect());
        client.call_tool(request).await.unwrap().structured_content.unwrap()
      };
      let source = "query Echo($n: Int!) {echo(n:$n)} mutation Reset {reset}";
      let result = run(&format!(
        r#"execute_operation(#{{query:`{source}`, variables:#{{n:7}}, operationName:"Echo"}})"#
      ))
      .await;
      assert_eq!(
        result["result"],
        json!({"data":{"echo":7},"errors":[{"message":"partial"}],"extensions":{"op":"Echo"}}),
        "{result}"
      );
      assert_eq!(
        run(r#"execute_operation(#{query:`query($n:Int!){echo(n:$n)}`, variables:#{n:3}}).data.echo"#).await["result"],
        3
      );
      let reset_request = format!(r#"#{{query:`{source}`, operationName:"Reset"}}"#);
      assert_eq!(
        run(&format!("validate_request({reset_request})")).await["result"],
        json!([])
      );
      let reset = run(&format!("execute_operation({reset_request})")).await;
      if mutations {
        assert_eq!(reset["result"]["data"]["reset"], true);
      } else {
        assert!(reset["error"].as_str().unwrap().contains("Mutations are disabled"));
      }
      for (doc, error) in [
        (source, "operationName"),
        ("{unknown}", "unknown"),
        ("subscription {event}", "Subscriptions"),
        ("{echo(n:0)}", "503"),
      ] {
        let reply = run(&format!("execute_operation(#{{query:`{doc}`}})")).await;
        assert!(reply["error"].as_str().unwrap().contains(error), "{reply}");
      }
    })
    .await;
  }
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
  assert!(!text.contains("--semantic-search"));
}

#[tokio::test]
async fn explicit_stdio_subcommand_serves_tools() {
  let schema = tempfile::NamedTempFile::new().unwrap();
  std::fs::write(schema.path(), "type Query { hello: String! }").unwrap();
  let path = schema.path().to_owned();
  with_args(
    ProtocolVersion::V_2026_07_28,
    &["stdio", "--schema", path.to_str().unwrap()],
    async |client| {
      assert_eq!(client.list_all_tools().await.unwrap().len(), 3);
      let call = CallToolRequestParams::new("execute")
        .with_arguments([("code".into(), json!("get_root_types().query"))].into_iter().collect());
      let result = client.call_tool(call).await.unwrap();
      assert_eq!(result.structured_content.unwrap()["result"], "Query");
    },
  )
  .await;
  schema.close().unwrap();
}
