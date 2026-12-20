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
use mockql_core::codemode::Execution;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ToolAnnotations};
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
  pub(super) fn tools(execution: &Execution) -> (ToolRouter<Self>, &'static str) {
    let hints = ToolAnnotations::default();
    let (mode, hints) = match execution {
      Execution::Offline => (
        "offline (live operations require --graphql-url)",
        hints.open_world(false).read_only(true),
      ),
      Execution::Queries(_) => (
        "live queries only (mutations require --allow-mutations)",
        hints.open_world(true).read_only(true),
      ),
      Execution::QueriesAndMutations(_) => ("live queries and mutations", hints.open_world(true).read_only(false)),
    };
    let router = ToolRouter::new()
      .with_route((Self::search_tool_attr(), Self::search))
      .with_route((Self::execute_tool_attr().with_annotations(hints), Self::execute));
    (router, mode)
  }

  /// Get root field and type counts plus the Rhai reference for `execute`.
  #[tool(annotations(read_only_hint = true, open_world_hint = false))]
  fn search(&self) -> String {
    self.reference.clone()
  }

  /// Run Rhai against the loaded schema; return JSON, not GraphQL nodes. Names exact; patterns ignore case, "" matches all.
  /// For a question, start with slice_schema("film characters and their homeworlds"). It returns SDL text with root paths and related fields. It may omit fields or be empty; validate against the full schema.
  /// slice_schema also accepts 1–4 phrases as an array. Options: #{operation: "query", max_bytes: 10000}; also mutation or subscription.
  /// For individual matches, pass the question and likely schema terms in one string. search_schema returns an array directly; each item has .coordinate, .signature and native .definition:
  /// search_schema("film characters", #{kinds: ["field"]}).map(|f| [f.coordinate, f.signature])
  /// Roots: get_root_fields_by_pattern("trip").query.map(|f| f.signature) (also .mutation, .subscription).
  /// Fields: get_fields("User") or get_fields(get_type("User")) accept a name or type; get_fields_by_pattern("User", ["name", "email"]).map(|f| f.signature).
  /// Summaries/search: describe_type("User", #{limit: 5}); search_schema("email", #{on: "User", limit: 5}). Types: get_types_by_pattern("user").map(|t| t.name).
  /// Paths: follow_fields(get_root_types().query, ["user", "id"]).required_arguments or find_paths(get_root_types().query, "User"); shortest_path returns names and type conditions without arguments.
  /// References: find_references("User").items are direct reference entries sorted by coordinate, exposing .coordinate, .kind, .signature and native .definition; get_references("User").fields are coordinate strings.
  /// For nested fields:
  /// get_root_fields_by_pattern("trip").query.map(|f| [f.signature, get_fields(get_type(f.type.named_type)).extract(0, 5).map(|c| c.signature)])
  /// Local: validate(source) checks a document. validate_request(request) also checks variable values. Both return errors or [].
  /// Request: #{query: source, variables: #{id: "1"}, operationName: "Film"}. Supply operationName for multiple operations.
  /// Batch independent discovery in one script, e.g. [get_fields(get_type("User")).map(|f| f.signature), get_input_fields(get_type("Filter")).map(|f| f.signature), get_values(get_type("Status")).map(|v| v.value), get_implementations(get_type("Node")).map(|t| t.name)].
  /// Opportunistically validate a draft operation locally in the same script result with validate(source) or validate_request(request); [] means no errors, not data.
  /// Reuse returned evidence and call again only to resolve a specific gap.
  /// Live: execute_operation(request) validates and sends the request to the configured endpoint. See search for availability.
  /// Fresh scope; {result, logs} or {error, logs} up to 32 KiB. Prefer text_only:true to avoid duplicate JSON. Use search for the full API.
  #[tool]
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
