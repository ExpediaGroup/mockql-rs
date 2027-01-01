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

mod execute;
mod reference;
mod search;

use super::server::Server;
use super::worker::Request;
use mockql_core::codemode::ScriptOutput;
use rmcp::ErrorData;
use rmcp::handler::server::router::tool::ToolRouter;
use tokio::sync::oneshot;

impl Server {
  pub(super) fn tools(flags: (bool, bool)) -> (ToolRouter<Self>, &'static str) {
    let (execute, mode) = Self::execute_tool(flags);
    let router = ToolRouter::new()
      .with_route((Self::reference_tool_attr(), Self::reference))
      .with_route((Self::search_tool_attr(), Self::search))
      .with_route((execute, Self::execute));
    (router, mode)
  }

  async fn run(&self, request: Request) -> Result<ScriptOutput, ErrorData> {
    let (reply, response) = oneshot::channel();
    let closed = || ErrorData::internal_error("Code mode worker stopped", None);
    self.scripts.send((request, reply)).await.map_err(|_| closed())?;
    response.await.map_err(|_| closed())
  }
}
