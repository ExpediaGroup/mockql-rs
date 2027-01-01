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

//! Serve one GraphQL schema over stdio or Streamable HTTP.
//! `transport` accepts MCP clients, `server` and `tools` dispatch calls to `worker`,
//! `skill` embeds the Code Mode skill, and `upstream` sends live GraphQL operations.

mod args;
mod server;
mod skill;
mod tools;
mod transport;
mod upstream;
mod worker;

pub(crate) use self::args::CodeModeArgs;
use self::server::Server;
use crate::CliError;

const TOOL_GUIDE: &str = "Start with search({query: \"your question\"}) for a GraphQL schema slice.\n\
                         Call reference({}) for the Rhai API.\n\
                         Run Rhai scripts with execute, for example execute({code: \"get_root_types()\"}).";

pub(crate) async fn exec_codemode(args: CodeModeArgs) -> Result<(), CliError> {
  let (args, port) = args.into_parts();
  let (tool_router, mode) = Server::tools(args.execution_flags());
  let skill = skill::manifest()?;
  let (scripts, worker) = worker::spawn(args, mode);
  let server = Server::new(scripts, tool_router, skill);
  let result = match port {
    Some(port) => transport::http::serve(server, port).await,
    None => transport::stdio::serve(server).await,
  };
  worker.shutdown().await;
  result
}
