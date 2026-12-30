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

//! MCP capabilities, request handlers, and the lifetime of the stdio scripting worker.

use super::{CodeModeArgs, skill};
use crate::CliError;
use apollo_compiler::ast::OperationType;
use apollo_compiler::{Schema, validation::Valid};
use mockql_core::codemode::{self, ScriptOutput, ScriptRuntime};
use rmcp::handler::server::common::reject_cursor;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{
  GetSkillRequestParams, GetSkillResult, Implementation, ListResourcesResult, ListSkillsResult, PaginatedRequestParams,
  ReadResourceRequestParams, ReadResourceResponse, ServerCapabilities, ServerConfig, Skill,
};
use rmcp::service::{QuitReason, RequestContext};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, tool_handler};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

pub(super) enum Request {
  Search(Option<Vec<String>>),
  Execute(String),
}

pub(super) struct Server {
  pub(super) scripts: mpsc::Sender<(Request, oneshot::Sender<ScriptOutput>)>,
  tool_router: ToolRouter<Self>,
  skill: Skill,
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
  fn get_info(&self) -> ServerConfig {
    let capabilities = ServerCapabilities::builder()
      .enable_tools()
      .enable_resources()
      .enable_skills()
      .build();
    ServerConfig::new(capabilities)
      .with_server_info(Implementation::new(env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION")))
      .with_instructions(
        "Start with search({query: \"your question\"}) for GraphQL schema discovery. Use execute for Rhai scripts and search({}) for the API reference.",
      )
  }

  async fn list_skills(
    &self,
    request: Option<PaginatedRequestParams>,
    _: RequestContext<RoleServer>,
  ) -> Result<ListSkillsResult, ErrorData> {
    reject_cursor(request.as_ref())?;
    Ok(ListSkillsResult::with_all_items(vec![self.skill.clone()]))
  }

  async fn get_skill(
    &self,
    request: GetSkillRequestParams,
    _: RequestContext<RoleServer>,
  ) -> Result<GetSkillResult, ErrorData> {
    if request.uri != self.skill.uri {
      return Err(ErrorData::invalid_params("Unknown skill URI", None));
    }
    Ok(GetSkillResult::new(self.skill.clone()))
  }

  async fn list_resources(
    &self,
    request: Option<PaginatedRequestParams>,
    _: RequestContext<RoleServer>,
  ) -> Result<ListResourcesResult, ErrorData> {
    reject_cursor(request.as_ref())?;
    Ok(ListResourcesResult::with_all_items(vec![skill::resource(&self.skill)]))
  }

  async fn read_resource(
    &self,
    request: ReadResourceRequestParams,
    _: RequestContext<RoleServer>,
  ) -> Result<ReadResourceResponse, ErrorData> {
    skill::read_resource(request.uri)
  }
}

pub(crate) async fn exec_codemode(args: CodeModeArgs) -> Result<(), CliError> {
  let (tool_router, mode) = Server::tools(args.execution_flags());
  let (scripts, mut requests) = mpsc::channel(1);
  let server = Server {
    scripts,
    tool_router,
    skill: skill::manifest()?,
  };
  // One blocking worker owns the non-Send Rhai engine. It loads the schema on the first tool call and
  // keeps it for the life of the process. A failed load is not cached, so the next call retries.
  tokio::task::spawn_blocking(move || {
    let handle = Handle::current();
    let mut loaded = None;
    while let Some((request, reply)) = requests.blocking_recv() {
      if reply.is_closed() {
        continue;
      }
      if loaded.is_none() {
        match handle.block_on(args.load()) {
          Ok((schema, execution)) => {
            loaded = Some((summary(&schema, mode), ScriptRuntime::with_execution(schema, execution)))
          }
          Err(err) => {
            let _ = reply.send(ScriptOutput {
              result: Err(format!("Schema load failed: {err}")),
              logs: Vec::new(),
            });
            continue;
          }
        }
      }
      let Some((summary, runtime)) = loaded.as_mut() else {
        continue;
      };
      let output = match request {
        Request::Execute(code) => runtime.execute(&code),
        Request::Search(Some(query)) => runtime.slice_schema(query),
        Request::Search(None) => ScriptOutput {
          result: Ok(Value::String(format!("{summary}\n{}", codemode::reference()))),
          logs: Vec::new(),
        },
      };
      let _ = reply.send(output);
    }
  });
  let service = server
    .serve(rmcp::transport::stdio())
    .await
    .map_err(|err| CliError::Message(format!("MCP initialization failed: {err}")))?;
  match service.waiting().await {
    Err(err) | Ok(QuitReason::JoinError(err)) => Err(CliError::Message(format!("MCP server failed: {err}"))),
    Ok(_) => Ok(()),
  }
}

fn summary(schema: &Valid<Schema>, mode: &str) -> String {
  let count = |kind| {
    schema
      .root_operation(kind)
      .and_then(|name| schema.get_object(name))
      .map_or(0, |t| t.fields.len())
  };
  format!(
    "Loaded schema: {} query, {} mutation, {} subscription fields; {} types including introspection. Execution: {mode}.",
    count(OperationType::Query),
    count(OperationType::Mutation),
    count(OperationType::Subscription),
    schema.types.len()
  )
}
