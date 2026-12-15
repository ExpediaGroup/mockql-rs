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

use super::definition::execute_operation;
use crate::codemode::tools::{MAX_STRING, ScriptContext};
use crate::codemode::{Execution, ScriptRuntime};
use crate::{GraphQLResponse, to_schema_with_mock_directive};
use serde_json::json;
use std::time::Instant;

const SCHEMA: &str =
  "type Query { hello: String } type Mutation { reset: Boolean } type Subscription { event: String }";

#[test]
fn offline_execution_reports_missing_transport_before_parsing() {
  let schema = to_schema_with_mock_directive(SCHEMA).unwrap();
  let error = ScriptRuntime::new(schema)
    .execute(r#"execute_operation(#{query:"invalid"})"#)
    .result
    .unwrap_err();
  assert!(error.contains("not configured"), "{error}");
}

#[test]
fn invalid_or_disallowed_operations_never_reach_the_transport() {
  let schema = to_schema_with_mock_directive(SCHEMA).unwrap();
  let mut engine = ScriptRuntime::with_execution(
    schema,
    Execution::Queries(Box::new(|_, _| panic!("unexpected request"))),
  );
  for (request, expected) in [
    ("#{}", "query"),
    ("#{query:`{hello}`, variables:[]}", "JSON-compatible"),
    ("#{query:`{hello}`, headers:#{}}", "Unknown request field"),
    (r#"#{query:`query($b:Boolean!){hello @skip(if:$b)}`}"#, "missing value"),
    (
      r#"#{query:`query($b:Boolean!){hello @skip(if:$b)}`, variables:#{b:1}}"#,
      "Boolean",
    ),
    (r#"#{query:`{missing}`}"#, "missing"),
    (r#"#{query:`query A {hello} query B {hello}`}"#, "operationName"),
    (r#"#{query:`query A {hello}`, operationName:"B"}"#, "No operation named"),
    (
      r#"#{query:`query A {hello} mutation B {reset}`, operationName:"B"}"#,
      "Mutations are disabled",
    ),
    (r#"#{query:`subscription {event}`}"#, "Subscriptions"),
    (
      r#"#{query:`{hello}`, variables:#{invalid:get_type("Query")}}"#,
      "JSON-compatible",
    ),
  ] {
    let error = engine
      .execute(&format!("execute_operation({request})"))
      .result
      .unwrap_err();
    assert!(error.contains(expected), "{request}: {error}");
  }
}

#[test]
fn execution_rechecks_a_request_edited_after_a_dry_run() {
  let schema = to_schema_with_mock_directive(SCHEMA).unwrap();
  let mut engine = ScriptRuntime::with_execution(
    schema,
    Execution::Queries(Box::new(|_, _| panic!("unexpected request"))),
  );
  let output = engine.execute(
    r#"
    let request = #{query:`query($b:Boolean!){hello @skip(if:$b)}`, variables:#{b:true}};
    print(validate_request(request));
    request.variables.b = 1;
    execute_operation(request)
  "#,
  );
  assert_eq!(output.logs, ["[]"]);
  assert!(output.result.unwrap_err().contains("Boolean"));
}

#[test]
fn execution_validates_but_preserves_original_variable_values() {
  let schema = to_schema_with_mock_directive("type Query { search(ids: [ID!]!, limit: Int): String }").unwrap();
  let mut engine = ScriptRuntime::with_execution(
    schema,
    Execution::Queries(Box::new(|request, _| {
      assert_eq!(json!(request.variables), json!({"ids":7}));
      Ok(GraphQLResponse::default())
    })),
  );
  engine
    .execute(
      r#"execute_operation(#{query:`query($ids:[ID!]!, $n:Int=5){search(ids:$ids, limit:$n)}`, variables:#{ids:7}})"#,
    )
    .result
    .unwrap();
}

#[test]
fn expired_deadline_prevents_dispatch_even_for_permitted_mutations() {
  let schema = to_schema_with_mock_directive(SCHEMA).unwrap();
  let context = ScriptContext::new(Execution::QueriesAndMutations(Box::new(|_, _| {
    panic!("unexpected request")
  })));
  context.deadline.set(Instant::now());
  let request = [("query".into(), "mutation {reset}".into())].into_iter().collect();
  let error = execute_operation(&schema, &context, request).unwrap_err();
  assert!(error.to_string().contains("deadline exceeded"));
}

#[test]
fn live_results_obey_rhai_limits_before_projection() {
  let schema = to_schema_with_mock_directive(SCHEMA).unwrap();
  let mut engine = ScriptRuntime::with_execution(
    schema,
    Execution::Queries(Box::new(|_, deadline| {
      assert!(deadline > Instant::now());
      Ok(GraphQLResponse::try_from(json!({"data":{"hello":"x".repeat(MAX_STRING + 1)}})).unwrap())
    })),
  );
  let error = engine
    .execute(r#"execute_operation(#{query:`{hello}`}).data.hello.len()"#)
    .result
    .unwrap_err();
  assert!(error.contains("string bytes"), "{error}");
}
