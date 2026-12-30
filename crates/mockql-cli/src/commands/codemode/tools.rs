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

use super::server::{Request, Server};
use mockql_core::codemode::{MAX_RESPONSE_BYTES, ScriptOutput};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ToolAnnotations};
use rmcp::{ErrorData, tool};
use serde_json::{Value, json};
use tokio::sync::oneshot;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
#[schemars(inline)]
enum Intent {
  One(String),
  Many(Vec<String>),
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchRequest {
  /// One natural-language question or 1–4 distinct topics, each up to 500 UTF-8 bytes. Omit for the Rhai reference.
  query: Option<Intent>,
}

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
    let router = ToolRouter::new()
      .with_route((Self::search_tool_attr(), Self::search))
      .with_route((execute, Self::execute));
    (router, mode)
  }

  /// Retrieve a partial GraphQL schema. Search for the entity, relationship and fields you need in one call.
  /// Use one short phrase per path, an array for independent topics. Omit query for the full Rhai reference.
  #[tool(annotations(read_only_hint = true, open_world_hint = false))]
  async fn search(&self, Parameters(request): Parameters<SearchRequest>) -> Result<CallToolResult, ErrorData> {
    let queries = request.query.map(|intent| match intent {
      Intent::One(query) => vec![query],
      Intent::Many(queries) => queries,
    });
    let discovery = queries.is_some();
    let output = self.run(Request::Search(queries)).await?;
    Ok(match output.result {
      Ok(Value::String(mut text)) => {
        if discovery && text.is_empty() {
          text.push_str("# No matching query path fits. Try other terms together, or browse query fields with execute.\n# get_fields(get_root_types().query).map(|f| f.name).extract(0, 40)");
        } else if discovery {
          text.push_str(
            "\n# Choose the path for the requested entity. Read only the fields you need.\n\
             # If a read returns errors, even with partial data, fix the query and retry before answering.\n\
             # Keep values verbatim, including null and [], unless asked to transform them.",
          );
        }
        CallToolResult::success(vec![ContentBlock::text(text)])
      }
      Ok(_) => return Err(ErrorData::internal_error("Expected schema text", None)),
      Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
    })
  }

  async fn run(&self, request: Request) -> Result<ScriptOutput, ErrorData> {
    let (reply, response) = oneshot::channel();
    let closed = || ErrorData::internal_error("Code mode worker stopped", None);
    self.scripts.send((request, reply)).await.map_err(|_| closed())?;
    response.await.map_err(|_| closed())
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
  async fn execute(&self, Parameters(request): Parameters<ExecuteRequest>) -> Result<CallToolResult, ErrorData> {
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
