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

use super::super::validate;
use super::variables::check_variables;
use crate::GraphQLSingleRequest;
use apollo_compiler::Schema;
use apollo_compiler::ast::OperationType;
use apollo_compiler::validation::Valid;
use rhai::{Dynamic, Map};

pub(in crate::codemode::registrar::functions) enum ValidatedRequest {
  Query(GraphQLSingleRequest),
  Mutation(GraphQLSingleRequest),
}

pub(in crate::codemode::registrar::functions) fn validate_request(
  schema: &Valid<Schema>,
  request: Map,
) -> Result<ValidatedRequest, Vec<String>> {
  if let Some(key) = request
    .keys()
    .find(|key| !matches!(key.as_str(), "query" | "variables" | "operationName"))
  {
    return Err(vec![format!(
      "Unknown request field `{key}`; use query, variables or operationName"
    )]);
  }
  let request: GraphQLSingleRequest = rhai::serde::from_dynamic(&Dynamic::from_map(request))
    .map_err(|err| vec![format!("Expected a JSON-compatible GraphQL request: {err}")])?;
  let doc = validate::document(schema, &request.query)?;
  let op = doc
    .operations
    .get(request.operation_name.as_deref())
    .map_err(|err| vec![err.message().to_string()])?;
  check_variables(schema, op, &request.variables).map_err(|err| vec![err])?;
  // Preserve the original inputs: the upstream applies defaults and custom scalar coercion.
  match op.operation_type {
    OperationType::Query => Ok(ValidatedRequest::Query(request)),
    OperationType::Mutation => Ok(ValidatedRequest::Mutation(request)),
    OperationType::Subscription => Err(vec!["Subscriptions are not supported".into()]),
  }
}
