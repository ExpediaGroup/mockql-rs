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

use super::definition::validate;
use crate::to_schema_with_mock_directive;

#[test]
fn compact_validation_locates_independent_input_errors_together() {
  let schema =
    to_schema_with_mock_directive("type Query { f(in: In!, ids: [ID!]): Int } input In { a: Int! }").unwrap();
  let messages = validate(&schema, "query($x:Int,$y:ID){\n f(in:{a:$x},\n ids:[$y])}").unwrap_err();
  assert_eq!(messages.len(), 2);
  assert!(messages[0].starts_with("2:10 Variable $x"), "{messages:?}");
  assert!(messages[1].starts_with("3:7 Variable $y"), "{messages:?}");
}

#[test]
fn validates_nested_variable_types_defaults_and_unique_input_keys_without_one_of() {
  let schema = to_schema_with_mock_directive(
    "input Range { start: Int!, end: Int! = 10, ids: [ID!] } type Query { find(ranges: [Range!]): String }",
  )
  .unwrap();
  for (source, cause) in [
    ("{find(ranges:[{start:1,start:2}])}", "Range.start"),
    ("query($n:Int){find(ranges:[{start:$n}])}", "expected Int!"),
    ("query($n:Int=null){find(ranges:{start:$n})}", "expected Int!"),
    ("query($ids:[ID]){find(ranges:{start:1,ids:$ids})}", "expected [ID!]"),
    ("query($i:ID){find(ranges:{start:1,ids:[$i]})}", "expected ID!"),
  ] {
    let error = validate(&schema, source).unwrap_err().join("\n");
    assert!(error.contains(cause), "{error}");
  }
  validate(
    &schema,
    "query($n:Int=1,$end:Int,$i:ID!){find(ranges:[{start:$n,end:$end,ids:[$i]}])}",
  )
  .unwrap();
}

#[test]
fn reports_invalid_children_without_a_spurious_empty_parent() {
  let schema = to_schema_with_mock_directive("type Query { child: Child } type Child { id: ID! }").unwrap();
  for (source, cause) in [("{child{missing}}", "missing"), ("{child{id{foo}}}", "scalar")] {
    let error = validate(&schema, source).unwrap_err().join("\n");
    assert!(
      error.contains(cause) && !error.contains("must have a subselection"),
      "{error}"
    );
  }
  assert!(
    validate(&schema, "{child}")
      .unwrap_err()
      .join("\n")
      .contains("must have a subselection")
  );
}

#[test]
fn validates_one_of_inside_lists_input_objects_and_defaults() {
  let schema = to_schema_with_mock_directive(
    "input Choice @oneOf { id: ID name: String } input Filter { choices: [Choice!] }
    directive @pick(by: Choice!) on FIELD | QUERY | INLINE_FRAGMENT | FRAGMENT_DEFINITION
    type Query { find(by: Filter): String }",
  )
  .unwrap();
  for op in [
    "{find(by:{choices:[{}]})}",
    "{find(by:{choices:{id:1,name:\"x\"}})}",
    "query($id: ID){find(by:{choices:[{id:$id}]})}",
    "query($f: Filter = {choices:[{id:null}]}){find(by:$f)}",
    "query Test @pick(by:{}) { find }",
    "{find @pick(by:{id:null})}",
    "{... on Query @pick(by:{name:\"a\",id:1}){find}}",
    "query A($n: ID!){...F} query B($n: ID){...F} fragment F on Query @pick(by:{id:$n}) {find}",
  ] {
    assert!(validate(&schema, op).unwrap_err().join("\n").contains("@oneOf"), "{op}");
  }
  validate(&schema, "query($id: ID!){find(by:{choices:[{id:$id},{name:\"x\"}]})}").unwrap();
  validate(&schema, "{find(by:null)}").unwrap();
}
