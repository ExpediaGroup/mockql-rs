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

//! MCP tools for inspecting a GraphQL schema with Rhai.

use super::server::Server;
use mockql_core::codemode::ScriptOutput;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ToolAnnotations};
use rmcp::{ErrorData, tool};
use serde_json::json;
use tokio::sync::oneshot;

const MAX_RESPONSE_BYTES: usize = 32 * 1024;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExecuteRequest {
  /// Rhai script to evaluate against the loaded GraphQL schema.
  code: String,
  /// Set true for a single JSON text payload without a duplicate structuredContent copy.
  #[serde(default)]
  text_only: bool,
}

impl Server {
  pub(super) fn tools((live, mutations): (bool, bool)) -> (ToolRouter<Self>, &'static str) {
    let hints = ToolAnnotations::default();
    let (mode, hints) = match (live, mutations) {
      (false, _) => (
        "offline (live operations require --graphql-url)",
        hints.open_world(false).read_only(true),
      ),
      (true, false) => (
        "live queries only (mutations require --allow-mutations)",
        hints.open_world(true).read_only(true),
      ),
      (true, true) => ("live queries and mutations", hints.open_world(true).read_only(false)),
    };
    let router = ToolRouter::new()
      .with_route((Self::search_tool_attr(), Self::search))
      .with_route((Self::execute_tool_attr().with_annotations(hints), Self::execute));
    (router, mode)
  }

  /// Get root field and type counts plus the Rhai reference for `execute`.
  #[tool(annotations(read_only_hint = true, open_world_hint = false))]
  async fn search(&self) -> Result<CallToolResult, ErrorData> {
    let output = self.run(None).await?;
    Ok(match output.result {
      Ok(reference) => CallToolResult::success(vec![ContentBlock::text(reference.as_str().unwrap_or_default())]),
      Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
    })
  }

  /// Send a script, or `None` for the reference, to the worker that owns the schema.
  async fn run(&self, code: Option<String>) -> Result<ScriptOutput, ErrorData> {
    let (reply, response) = oneshot::channel();
    let closed = || ErrorData::internal_error("Code mode worker stopped", None);
    self.scripts.send((code, reply)).await.map_err(|_| closed())?;
    response.await.map_err(|_| closed())
  }

  /// Run Rhai against the loaded schema. Return JSON values, not raw GraphQL nodes. Each call has a fresh scope.
  /// If you have the operation, skip discovery and validate it. Otherwise:
  /// 1. Start with slice_schema and the whole question. It returns SDL with the relevant fields, their arguments and the root paths to them:
  /// slice_schema("film characters and their homeworlds")
  /// For separate topics, pass up to four phrases: slice_schema(["film characters", "planet climate"]).
  /// 2. The slice may be incomplete. Look up only what is missing, several types per script:
  /// [get_fields("User").map(|f| f.signature), get_input_fields("UserFilter").map(|f| f.signature), get_values("Role").map(|v| v.value)]
  /// 3. Check the operation against the full schema before running it: validate(source) or validate_request(#{query: source, variables: #{id: "1"}}). Both return errors or [].
  /// When requested and enabled, execute_operation(request) validates before sending. Run mutations only on explicit request.
  /// Other lookups:
  /// For ranked matches, put the question and likely schema terms in one string. It returns an array:
  /// search_schema("film characters", #{kinds: ["field"], limit: 5}).map(|f| [f.coordinate, f.signature])
  /// find_paths(get_root_types().query, "User") lists paths to a type or field.
  /// describe_type("User", #{limit: 5}).fields returns signature strings. The limit is 1 to 50. Each field f in get_fields("User") has f.signature, f.arguments and f.type.named_type.
  /// The result and logs share a 32 KiB limit. Set text_only: true to avoid duplicate JSON. Call search only for the full Rhai reference and execution mode.
  #[tool]
  async fn execute(&self, Parameters(request): Parameters<ExecuteRequest>) -> Result<CallToolResult, ErrorData> {
    let output = self.run(Some(request.code)).await?;
    let mut response = match output.result {
      Ok(result) => CallToolResult::structured(json!({"result": result, "logs": output.logs})),
      Err(error) => CallToolResult::structured_error(json!({"error": error, "logs": output.logs})),
    };
    // rmcp already serialized the JSON payload for text-only clients.
    if let Some(text) = response.content.first().and_then(|c| c.as_text())
      && text.text.len() > MAX_RESPONSE_BYTES
    {
      response = CallToolResult::structured_error(json!({
        "error": format!("Response is {} bytes (limit {MAX_RESPONSE_BYTES} including logs). Narrow the pattern, use .signature, page arrays with .extract(0, 10) or SDL with .sub_string(0, 8000), or print less.", text.text.len()),
        "logs": []
      }));
    }
    if request.text_only {
      response.structured_content = None;
    }
    Ok(response)
  }
}
