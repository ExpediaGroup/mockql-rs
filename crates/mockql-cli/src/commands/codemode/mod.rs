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

//! Serve a single GraphQL schema over MCP stdio.
//! `server` handles stdio, `tools` exposes the script worker, `upstream` sends live operations.

mod args;
mod server;
mod skill;
mod tools;
mod upstream;

pub(crate) use self::args::CodeModeArgs;
pub(crate) use self::server::exec_codemode;

const TOOL_GUIDE: &str = "Start with search({query: \"your question\"}) for a GraphQL schema slice.\n\
                         Call reference({}) for the Rhai API.\n\
                         Run Rhai scripts with execute, for example execute({code: \"get_root_types()\"}).";
