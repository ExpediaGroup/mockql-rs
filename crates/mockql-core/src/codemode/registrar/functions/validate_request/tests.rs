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

use crate::codemode::ScriptRuntime;
use crate::to_schema_with_mock_directive;
use serde_json::json;

#[test]
fn offline_validation_checks_inputs_for_the_selected_operation() {
  let schema = to_schema_with_mock_directive("type Query { echo(n: Int!): Int }").unwrap();
  let mut runtime = ScriptRuntime::new(schema);
  let setup = r#"
    let source = `query A($n:Int!){echo(n:$n)}`;
    let both = source + ` query B($x:Int! = 3){echo(n:$x)}`;
  "#;
  let mut run = |code: &str| runtime.execute(&format!("{setup} {code}")).result.unwrap();
  for code in [
    "validate(source)",
    "validate(both)",
    "validate_request(#{query: source, variables: #{n:1}})",
    r#"validate_request(#{query: both, operationName: "B"})"#,
  ] {
    assert_eq!(run(code), json!([]), "{code}");
  }
  for (request, expected) in [
    ("#{}", "query"),
    ("#{query: source}", "missing value"),
    ("#{query: source, variables: #{}}", "missing value"),
    ("#{query: source, variables: #{n:()}}", "null value"),
    (r#"#{query: source, variables: #{n:"1"}}"#, "Int"),
    ("#{query: both}", "operationName"),
    (r#"#{query: both, operationName:"A"}"#, "missing value"),
    (r#"#{query: both, operationName:"C"}"#, "No operation named"),
    (
      r#"#{query: source, variables: #{n:get_type("Query")}}"#,
      "JSON-compatible",
    ),
    ("#{query: `{missing}`}", "missing"),
    (r#"#{query: source, operation_name:"A"}"#, "operationName"),
  ] {
    let errors = run(&format!("validate_request({request})"));
    assert!(errors[0].as_str().unwrap().contains(expected), "{request}: {errors}");
  }
}

#[test]
fn offline_requests_allow_mutations_but_not_subscriptions() {
  let schema = to_schema_with_mock_directive(
    "type Query { hello: String } type Mutation { reset: Boolean } type Subscription { event: String }",
  )
  .unwrap();
  let result = ScriptRuntime::new(schema)
    .execute(
      r#"
    let events = `subscription { event }`;
    [validate_request(#{query: `mutation { reset }`}), validate(events), validate_request(#{query: events})]
  "#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!([[], [], ["Subscriptions are not supported"]]));
}

#[test]
fn coerces_lists_and_checks_nested_one_of_inputs() {
  let schema = to_schema_with_mock_directive(
    "input Choice @oneOf { id: ID label: String }
     input Filter { choices: [Choice!]! }
     type Query { find(filter: Filter!): ID }",
  )
  .unwrap();
  let result = ScriptRuntime::new(schema)
    .execute(
      r#"
        let source = `query($f:Filter!){find(filter:$f)}`;
        [#{id:1}, [#{label:"x"}], #{}, [#{id:1}, #{label:()}], #{id:1,label:"x"}]
          .map(|items| validate_request(#{query: source, variables: #{f:#{choices:items}}}))
      "#,
    )
    .result
    .unwrap();
  assert_eq!(result[0], json!([]));
  assert_eq!(result[1], json!([]));
  for i in 2..5 {
    assert!(result[i][0].as_str().unwrap().contains("Choice @oneOf"), "{result}");
  }
}
