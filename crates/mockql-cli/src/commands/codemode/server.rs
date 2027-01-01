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

//! MCP server capabilities and skill and resource handlers.

use super::skill;
use super::worker::Sender;
use rmcp::handler::server::common::reject_cursor;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{
  GetSkillRequestParams, GetSkillResult, Implementation, ListResourcesResult, ListSkillsResult, PaginatedRequestParams,
  ReadResourceRequestParams, ReadResourceResponse, ServerCapabilities, ServerConfig, Skill,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool_handler};

#[derive(Clone)]
pub(super) struct Server {
  pub(super) scripts: Sender,
  tool_router: ToolRouter<Self>,
  skill: Skill,
}

impl Server {
  pub(super) fn new(scripts: Sender, tool_router: ToolRouter<Self>, skill: Skill) -> Self {
    Self {
      scripts,
      tool_router,
      skill,
    }
  }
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
      .with_instructions(super::TOOL_GUIDE)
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
