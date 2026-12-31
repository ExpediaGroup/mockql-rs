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
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{ErrorData, tool};
use serde_json::Value;

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
#[schemars(inline)]
enum Intent {
  One(String),
  Many(Vec<String>),
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchRequest {
  /// One natural-language question or 1–4 distinct topics, each up to 500 UTF-8 bytes.
  query: Intent,
}

impl Server {
  /// Retrieve a partial GraphQL schema. Search for the entity, relationship and fields you need in one call.
  /// Use one short phrase per path, an array for independent topics.
  #[tool(annotations(read_only_hint = true, open_world_hint = false))]
  pub(super) async fn search(
    &self,
    Parameters(request): Parameters<SearchRequest>,
  ) -> Result<CallToolResult, ErrorData> {
    let queries = match request.query {
      Intent::One(query) => vec![query],
      Intent::Many(queries) => queries,
    };
    let output = self.run(Request::Search(queries)).await?;
    Ok(match output.result {
      Ok(Value::String(mut text)) => {
        if text.is_empty() {
          text.push_str("# No matching query path fits. Try other terms together, or browse query fields with execute.\n# get_fields(get_root_types().query).map(|f| f.name).extract(0, 40)");
        } else {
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
}
