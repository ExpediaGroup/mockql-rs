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

use super::super::ScriptResult;
use super::super::validate_request::{ValidatedRequest, validate_request};
use crate::codemode::{Execution, tools::ScriptContext};
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use rhai::{Dynamic, Map};
use std::time::Instant;

pub(super) fn execute_operation(
  schema: &Valid<Schema>,
  context: &ScriptContext,
  request: Map,
) -> ScriptResult<Dynamic> {
  let (send, allow_mutations) = match &context.execution {
    Execution::Offline => return Err("Live GraphQL execution is not configured".into()),
    Execution::Queries(send) => (send, false),
    Execution::QueriesAndMutations(send) => (send, true),
  };
  let request = match validate_request(schema, request).map_err(|errors| errors.join("\n"))? {
    ValidatedRequest::Query(request) => request,
    ValidatedRequest::Mutation(request) if allow_mutations => request,
    ValidatedRequest::Mutation(_) => return Err("Mutations are disabled".into()),
  };
  let deadline = context.deadline.get();
  if Instant::now() >= deadline {
    return Err("Script deadline exceeded".into());
  }
  rhai::serde::to_dynamic(send(request, deadline)?)
}
