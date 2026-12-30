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

//! Rhai schema exploration and optional GraphQL execution.
//!
//! Build [`ScriptRuntime`] once per schema. Each [`ScriptRuntime::execute`] call gets a fresh
//! script scope. [`reference()`] describes the bindings without loading a schema.

mod registrar;
mod tools;

pub use tools::{ScriptOutput, ScriptRuntime, reference};

use crate::{GraphQLResponse, GraphQLSingleRequest};
use std::time::Instant;

/// Maximum JSON response size for the Code Mode execute tool, including any logs.
pub const MAX_RESPONSE_BYTES: usize = 40 * 1024;

/// Host transport for a validated, permitted operation. The callback must respect
/// the script deadline because Rhai cannot interrupt a blocking host call.
pub type Executor = Box<dyn Fn(GraphQLSingleRequest, Instant) -> Result<GraphQLResponse, String> + Send>;

/// Live operations a script may send. Offline scripts have no transport.
pub enum Execution {
  /// Schema exploration and validation only.
  Offline,
  /// Only queries may reach the host.
  Queries(Executor),
  /// Both queries and mutations may reach the host.
  QueriesAndMutations(Executor),
}
