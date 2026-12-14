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
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, ServerHandler, tool, tool_handler, tool_router};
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

#[tool_router]
impl Server {
  /// Get root field and type counts plus the Rhai reference for `execute`.
  #[tool(annotations(read_only_hint = true, open_world_hint = false))]
  fn search(&self) -> String {
    self.reference.clone()
  }

  /// Run Rhai against the loaded schema; return JSON, not GraphQL nodes. Names exact; patterns ignore case, "" matches all.
  /// Discover coordinates locally: search_schema(["repository forks", "fork owners"], #{kinds: ["field"], limit: 10}).
  /// Pass a phrase or independent synonyms. Results include .coordinate, .signature and native .definition.
  /// Roots: get_root_fields_by_pattern("trip").query.map(|f| f.signature) (also .mutation, .subscription).
  /// Fields: get_fields(get_type("User")).map(|f| f.signature). Types: get_types_by_pattern("user").map(|t| t.name).
  /// Required args: get_field(get_type(get_root_types().query),"user").arguments.filter(|a| a.is_required).map(|a| a.signature)
  /// For nested fields:
  /// get_root_fields_by_pattern("trip").query.map(|f| [f.signature, get_fields(get_type(f.type.named_type)).extract(0, 5).map(|c| c.signature)])
  /// Paths: shortest_path(get_root_types().query,"User"). References: get_references("User").fields.
  /// Validate locally: validate(source) returns short errors or [] if valid. parse(source) returns a document or throws.
  /// Fresh scope; {result, logs} or {error, logs} up to 32 KiB. Prefer text_only:true to avoid duplicate JSON. Use search for the full API.
  #[tool(annotations(read_only_hint = true, open_world_hint = false))]
  async fn execute(&self, Parameters(request): Parameters<ExecuteRequest>) -> Result<CallToolResult, ErrorData> {
    let (reply, response) = oneshot::channel();
    let closed = || ErrorData::internal_error("Code mode worker stopped", None);
    self.scripts.send((request.code, reply)).await.map_err(|_| closed())?;
    let output = response.await.map_err(|_| closed())?;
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

#[tool_handler(
  name = "mockql",
  instructions = "Use execute directly to inspect the GraphQL schema. Call search only if you need the full Rhai API."
)]
impl ServerHandler for Server {}
