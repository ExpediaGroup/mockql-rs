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

//! Stdio MCP session with one reusable scripting worker.

use crate::CliError;
use apollo_compiler::Schema;
use apollo_compiler::ast::OperationType;
use apollo_compiler::validation::Valid;
use mockql_core::codemode::{self, CodeMode, Output};
use rmcp::ServiceExt;
use rmcp::service::QuitReason;
use tokio::sync::{mpsc, oneshot};

pub(super) struct Server {
  pub(super) scripts: mpsc::Sender<(String, oneshot::Sender<Output>)>,
  pub(super) reference: String,
}

pub(super) async fn serve(schema: Valid<Schema>) -> Result<(), CliError> {
  let (scripts, mut requests) = mpsc::channel(1);
  let count = |kind| {
    schema
      .root_operation(kind)
      .and_then(|name| schema.get_object(name))
      .map_or(0, |t| t.fields.len())
  };
  let server = Server {
    scripts,
    reference: format!(
      "Loaded schema: {} query, {} mutation, {} subscription fields; {} types including introspection.\n{}",
      count(OperationType::Query),
      count(OperationType::Mutation),
      count(OperationType::Subscription),
      schema.types.len(),
      codemode::reference()
    ),
  };
  // One blocking worker owns the non-Send Rhai engine and reuses its schema registrations.
  tokio::task::spawn_blocking(move || {
    let mut engine = CodeMode::new(schema);
    while let Some((code, reply)) = requests.blocking_recv() {
      if !reply.is_closed() {
        let _ = reply.send(engine.execute(&code));
      }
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
