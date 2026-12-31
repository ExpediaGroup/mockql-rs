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

use super::{Request, Server};
use mockql_core::codemode::MAX_RESPONSE_BYTES;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Tool, ToolAnnotations};
use rmcp::{ErrorData, tool};
use serde_json::json;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct ExecuteRequest {
  /// Rhai script to evaluate against the loaded GraphQL schema.
  code: String,
  /// Set true for a single JSON text payload without a duplicate structuredContent copy.
  #[serde(default)]
  text_only: bool,
}

impl Server {
  pub(super) fn execute_tool((live, mutations): (bool, bool)) -> (Tool, &'static str) {
    let hints = ToolAnnotations::default();
    let (mode, hints, execution) = match (live, mutations) {
      (false, _) => (
        "offline (live operations require --graphql-url)",
        hints.open_world(false).read_only(true),
        "Offline schema only. Run GraphQL separately.",
      ),
      (true, false) => (
        "live queries only (mutations require --allow-mutations)",
        hints.open_world(true).read_only(true),
        "execute_operation(#{query: source}) validates and runs live queries only.",
      ),
      (true, true) => (
        "live queries and mutations",
        hints.open_world(true).read_only(false),
        "execute_operation(#{query: source}) validates and runs live queries. Run mutations only on explicit request.",
      ),
    };
    let mut execute = Self::execute_tool_attr().with_annotations(hints);
    execute.description = Some(format!("{}\n{execution}", execute.description.as_deref().unwrap_or_default()).into());
    (execute, mode)
  }

  /// Run Rhai. Each call starts fresh. Return JSON in the last expression (40 KiB).
  /// Get up to three locally validated query drafts from keywords or exact Owner.field coordinates.
  /// query_examples("orders status total")
  /// Check each .query for missing selections and supply all declared variables, including filters.
  /// Batch exact names and coordinates missing from search.
  /// inspect_schema(["Query.user", "User", "UserFilter", "Role"])
  /// Return the map directly. Its .fields items are strings. For field objects use get_fields("User").map(|f| f.name).
  /// Limit excerpt size or change operation root.
  /// slice_schema(["film characters", "planet climate"], #{max_bytes: 4000, operation: "query"})
  /// Rank a phrase or 1–4 alternatives. Limit 1–50. Use fuzzy: true for misspelled field names.
  /// search_schema(["movies", "film characters"], #{kinds: ["field"], limit: 5}).map(|f| [f.coordinate, f.signature])
  /// validate(source) checks an operation locally.
  /// draft_query("{ product { title } }") adds typed variables for required arguments. Supply their values.
  #[tool]
  pub(super) async fn execute(
    &self,
    Parameters(request): Parameters<ExecuteRequest>,
  ) -> Result<CallToolResult, ErrorData> {
    let output = self.run(Request::Execute(request.code)).await?;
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
