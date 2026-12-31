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
#[serde(deny_unknown_fields)]
#[schemars(extend("properties" = {}))]
pub(super) struct ReferenceRequest {}

impl Server {
  /// Get the Rhai API reference for `execute`, schema counts and execution mode as plain text. Takes no arguments.
  #[tool(annotations(read_only_hint = true, open_world_hint = false))]
  pub(super) async fn reference(&self, _: Parameters<ReferenceRequest>) -> Result<CallToolResult, ErrorData> {
    Ok(match self.run(Request::Reference).await?.result {
      Ok(Value::String(text)) => CallToolResult::success(vec![ContentBlock::text(text)]),
      Ok(_) => return Err(ErrorData::internal_error("Expected reference text", None)),
      Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
    })
  }
}
