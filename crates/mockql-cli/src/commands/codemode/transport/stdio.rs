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

//! Stdio MCP transport.

use super::super::server::Server;
use crate::CliError;
use rmcp::ServiceExt;
use rmcp::service::QuitReason;

pub(in super::super) async fn serve(server: Server) -> Result<(), CliError> {
  let service = server
    .serve(rmcp::transport::stdio())
    .await
    .map_err(|err| CliError::Message(format!("MCP initialization failed: {err}")))?;
  match service.waiting().await {
    Err(err) | Ok(QuitReason::JoinError(err)) => Err(CliError::Message(format!("MCP server failed: {err}"))),
    Ok(_) => Ok(()),
  }
}
