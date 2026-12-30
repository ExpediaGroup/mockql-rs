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

use super::{ScriptOutput, ScriptRuntime};
use crate::to_schema_with_mock_directive;
use serde_json::json;

fn run(code: &str) -> ScriptOutput {
  let schema = to_schema_with_mock_directive(include_str!("../../../graphql/schema.graphql")).unwrap();
  ScriptRuntime::new(schema).execute(code)
}

#[test]
fn patterns_cross_name_casing_but_exact_lookups_stay_strict() {
  let output = run(
    r#"
    let r = get_root_fields_by_pattern("prOduct");
    [r.query.map(|f| f.signature), r.mutation.map(|f| f.signature),
     get_types_by_pattern("prOduct").map(|t| t.name), get_directive_definitions_by_pattern("MOCK")[0].name]
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      [
        "recommendedProducts: [Product]",
        "topProducts(first: Int = 5): [Product]"
      ],
      ["createProduct(upc: ID!, name: String): Product"],
      ["Product"],
      "mock"
    ])
  );
  assert!(run(r#"get_type("product")"#).result.is_err());
  assert!(run(r#"get_field(get_type("Product"), "ID")"#).result.is_err());
}

#[test]
fn get_types_excludes_only_introspection_and_preserves_wildcard_search() {
  let result = run(
    r#"let all = get_types_by_pattern("");
    [all.some(|t| t.name == "__Type"), get_types().map(|t|t.name) == all.filter(|t|!t.name.starts_with("__")).map(|t|t.name)]"#,
  );
  assert_eq!(result.result.unwrap(), json!([true, true]));
}

#[test]
fn getter_aliases_preserve_types_and_optional_values() {
  let schema = to_schema_with_mock_directive(
    r#"enum Status { OLD @deprecated(reason: "legacy") CURRENT }
    type Query { items(id: ID!, first: Int = 5, old: Int @deprecated(reason: "unused")): [Status!]! @deprecated(reason: "moved") }"#,
  )
  .unwrap();
  let mut engine = ScriptRuntime::new(schema);
  let result = engine.execute(
    r#"let f = resolve_schema_coordinate("Query.items");
    let t = f.type;
    [t.namedType, t.signature, t.typeKind, t.isList, t.isNonNull, f.deprecationReason,
     f.args.map(|a| [a.name, a.isRequired, a.hasDefaultValue, a.defaultValue?.text, a.type.signature, a.deprecationReason]),
     get_values(get_type(t.namedType)).map(|v| v.deprecationReason)]"#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      "Status",
      "[Status!]!",
      "non_null_list",
      true,
      true,
      "moved",
      [
        ["id", true, false, null, "ID!", null],
        ["first", false, true, "5", "Int", null],
        ["old", false, false, null, "Int", "unused"]
      ],
      ["legacy", null]
    ])
  );
  assert!(
    engine
      .execute(r#"get_fields("Query")[0].args"#)
      .result
      .unwrap_err()
      .contains("InputValueDefinition")
  );
}

#[test]
fn aliases_work_on_typed_operations_and_directives() {
  let schema =
    to_schema_with_mock_directive("directive @tag(n: Int) on FIELD type Query { item(n: Int): Int }").unwrap();
  let result = ScriptRuntime::new(schema).execute(
    r#"
    let doc = parse(`query Q($n: Int = null) { item(n: $n) @tag(n: 3) }`);
    let v = doc.operations[0].variables[0];
    let out = [v.hasDefaultValue, v.defaultValue.text, resolve_schema_coordinate("@tag").args[0].signature];
    visit(doc, #{field: |f| { out.push(f.args[0].value.text); }, directive: |d| { out.push(d.args[0].value.text); }});
    out
  "#,
  );
  assert_eq!(result.result.unwrap(), json!([true, "null", "n: Int", "$n", "3"]));
}

#[test]
fn compatibility_getters_are_not_advertised_in_the_reference() {
  let reference = crate::codemode::reference();
  for (receiver, canonical, alias, return_type) in [
    ("Type", "text", "signature", "String"),
    ("Type", "named_type", "namedType", "String"),
    ("Type", "is_list", "isList", "bool"),
    ("Type", "is_non_null", "isNonNull", "bool"),
    (
      "Type",
      "type_kind",
      "typeKind",
      "named|non_null_named|list|non_null_list",
    ),
    ("FieldDefinition", "arguments", "args", "[InputValueDefinition]"),
    ("FieldDefinition", "deprecation_reason", "deprecationReason", "String?"),
    ("InputValueDefinition", "is_required", "isRequired", "bool"),
    ("InputValueDefinition", "has_default_value", "hasDefaultValue", "bool"),
    ("InputValueDefinition", "default_value", "defaultValue", "Value?"),
    (
      "InputValueDefinition",
      "deprecation_reason",
      "deprecationReason",
      "String?",
    ),
    (
      "EnumValueDefinition",
      "deprecation_reason",
      "deprecationReason",
      "String?",
    ),
    ("DirectiveDefinition", "arguments", "args", "[InputValueDefinition]"),
    ("VariableDefinition", "has_default_value", "hasDefaultValue", "bool"),
    ("VariableDefinition", "default_value", "defaultValue", "Value?"),
    ("Field", "arguments", "args", "[Argument]"),
    ("Directive", "arguments", "args", "[Argument]"),
  ] {
    let line = reference
      .lines()
      .find(|line| line.starts_with(&format!("  {receiver} {{")))
      .unwrap_or_else(|| panic!("{receiver}"));
    assert!(
      line.contains(&format!(" {canonical}: {return_type},")),
      "{receiver}.{canonical}: {line}"
    );
    assert!(!line.contains(&format!(" {alias}:")), "{receiver}.{alias}: {line}");
  }
}

#[test]
fn missing_defaults_are_null_but_explicit_null_is_a_graphql_value() {
  let schema = to_schema_with_mock_directive("type Query { test(a: Int, b: Int = null): Int }").unwrap();
  let output = ScriptRuntime::new(schema).execute(
    r#"
    let args = get_field(get_type("Query"), "test").arguments;
    let vars = parse(`query Q($a: Int, $b: Int = null) { test(a: $a, b: $b) }`).operations[0].variables;
    [args.map(|a| [a.signature, a.default_value?.text]), vars.map(|v| v.default_value?.text),
     vars.map(|v| [v.type.named_type, v.variable_type.text])]
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      [["a: Int", null], ["b: Int = null", "null"]],
      [null, "null"],
      [["Int", "Int"], ["Int", "Int"]]
    ])
  );
}

#[test]
fn follows_root_return_types_and_abstract_types() {
  let result = run(
    r#"
    let roots = get_root_fields_by_pattern("search");
    let field = roots.query[0];
    let union = get_type(field.type.named_type);
    let product = get_implementations(union)[0];
    let node = get_interfaces(product)[0];
    [type_of(field), field.type.text, roots.mutation.len(), roots.subscription.len(),
     is_abstract(union), is_union(union), is_interface(node), get_fields(node).map(|f| f.name),
     get_implementations(node).map(|t| t.name), get_types_by_pattern("Product").map(|t| t.kind),
     is_leaf(get_type("Category")), get_values(get_type("Category")).map(|v| v.value)]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      "FieldDefinition",
      "[SearchResult]",
      0,
      0,
      true,
      true,
      true,
      ["id", "createdAt"],
      ["Product", "Review", "User"],
      ["object"],
      true,
      ["TECH", "SPORTS", "NEWS"]
    ])
  );
}

#[test]
fn custom_roots_expose_metadata_and_input_defaults() {
  let schema = to_schema_with_mock_directive(
    r#"
    schema { query: Catalog }
    input Filter { first: Int! = 3 }
    type Catalog { "All items" items(filter: Filter!): [String!]! @deprecated }
  "#,
  )
  .unwrap();
  let result = ScriptRuntime::new(schema).execute(
    r#"
    let f = get_root_fields_by_pattern("").query[0];
    let arg = get_field(get_type("Catalog"), f.name).arguments[0];
    let input = get_type(arg.type.named_type);
    let first = get_input_fields(input)[0];
    [f.description, f.deprecation_reason, f.type.type_kind, arg.is_required, is_input_object(input),
     first.is_required, first.default_value.text, get_directive_definitions_by_pattern("mock")[0].locations,
     get_root_types(), get_directive_definitions_by_pattern("mock")[0].is_injected,
     get_directive_definitions_by_pattern("deprecated")[0].is_builtin]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      "All items",
      "No longer supported",
      "non_null_list",
      true,
      true,
      false,
      "3",
      ["QUERY", "MUTATION", "FIELD"], {"query":"Catalog"}, true, true
    ])
  );
}

#[test]
fn indexes_root_groups_by_operation_kind_and_identifies_one_of_inputs() {
  let schema =
    to_schema_with_mock_directive("input Choice @oneOf { id: ID label: String } type Query { find(by: Choice): ID }")
      .unwrap();
  let mut mode = ScriptRuntime::new(schema);
  let result = mode.execute(
    r#"let roots=get_root_fields_by_pattern(""); let f=roots[get_root_types().keys()[0]][0];
    [f.name, get_type(f.arguments[0].type.named_type).is_one_of, get_type("ID").is_one_of, roots["mutation"].len()]"#,
  );
  assert_eq!(result.result.unwrap(), json!(["find", true, false, 0]));
  assert!(
    mode
      .execute(r#"get_root_fields_by_pattern("")["wrong"]"#)
      .result
      .is_err()
  );
  let reference = crate::codemode::reference();
  assert!(reference.contains("RootFields {"));
  assert!(reference.contains("RootField {"));
  assert!(reference.contains("map(roots: RootFields, mapper: Fn) -> [Dynamic]"));
}

#[test]
fn get_fields_by_name_matches_typed_lookup() {
  let schema = to_schema_with_mock_directive(
    "schema { query: Catalog }
     interface Node { id: ID! }
     type Product implements Node { id: ID! name: String }
     type Catalog { product: Product }",
  )
  .unwrap();
  let result = ScriptRuntime::new(schema).execute(
    r#"
    let name = get_fields(get_root_types().query)[0].type.named_type;
    [get_fields(name).map(|f| f.signature), get_fields(get_type(name)).map(|f| f.signature),
     get_fields("Node").map(|f| f.signature), get_fields(get_type("Node")).map(|f| f.signature), get_fields("ID")]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      ["id: ID!", "name: String"],
      ["id: ID!", "name: String"],
      ["id: ID!"],
      ["id: ID!"],
      []
    ])
  );
}

#[test]
fn mapping_root_fields_keeps_operation_and_declaring_type() {
  let schema = to_schema_with_mock_directive(
    "schema { query: Read mutation: Write subscription: Watch }
     type Read { item(id: ID!): String items: [String!]! other: ID }
     type Write { item: Boolean }
     type Watch { item: ID! }",
  )
  .unwrap();
  let mut runtime = ScriptRuntime::new(schema);
  let output = runtime.execute(
    r#"
    let roots = get_root_fields_by_pattern("ItEm");
    let mapped = roots.map(|f| [f.operation, f.coordinate, f.name, f.signature, f.type.named_type]);
    [mapped, roots.query[0].signature, roots["mutation"][0].name, roots.subscription[0].signature,
     roots.map(|f| f.definition.argument_count),
     get_root_fields_by_pattern("absent").map(|f| f.signature)]
    "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      [
        ["query", "Read.item", "item", "item(id: ID!): String", "String"],
        ["query", "Read.items", "items", "items: [String!]!", "String"],
        ["mutation", "Write.item", "item", "item: Boolean", "Boolean"],
        ["subscription", "Watch.item", "item", "item: ID!", "ID"]
      ],
      "item(id: ID!): String",
      "item",
      "item: ID!",
      [1, 0, 0, 0],
      []
    ])
  );
  let error = runtime.execute(r#"get_root_fields_by_pattern("item").map(|f| { throw f.coordinate; })"#);
  assert!(error.result.unwrap_err().contains("Read.item"));
}

#[test]
fn standard_directive_names_and_recovery_hints_are_unambiguous() {
  let schema = to_schema_with_mock_directive("directive @oneOf on INPUT_OBJECT type Query { hello: String }").unwrap();
  let result = ScriptRuntime::new(schema)
    .execute(r#"let d=get_directive_definitions_by_pattern("oneOf")[0]; [d.is_builtin,d.is_injected]"#);
  assert_eq!(result.result.unwrap(), json!([true, false]));
  for (code, expected) in [
    (
      r#"get_type("user")"#,
      "get_type: schema has no type named `user`; did you mean `User`?",
    ),
    (
      r#"get_fields("user")"#,
      "get_fields: schema has no type named `user`; did you mean `User`?",
    ),
    (
      r#"get_fields("Missing")"#,
      "get_fields: schema has no type named `Missing`; use get_types_by_pattern to find names",
    ),
    ("get_fields(42)", r#"get_fields("User").map(|f| f.signature)"#),
    (
      r#"visit(parse("{me{name}}"),#{feild:|f|print(f.name)})"#,
      "unknown callback `feild`",
    ),
    (
      r#"visit(parse("{me{name}}"),#{field:#{enetr:|f|print(f.name)}})"#,
      "field.enetr",
    ),
  ] {
    let error = run(code).result.unwrap_err();
    assert!(error.contains(expected), "{error}");
  }
}

#[test]
fn existing_mock_directive_is_not_injected() {
  assert_eq!(
    run(r#"get_directive_definitions_by_pattern("mock")[0].is_injected"#)
      .result
      .unwrap(),
    json!(false)
  );
}

#[test]
fn syntax_visitor_sees_definitions_once_in_source_order_and_arrays_in_paths() {
  let output = run(
    r#"
    let doc = parse(`fragment F on User { label: name } query Q { me { ...F ...F } }`);
    let events = [];
    visit(doc, #{
      enter: |n| { if n.kind == "FragmentDefinition" || n.kind == "OperationDefinition" { events.push(n.name.value); } },
      Field: |n, key, parent, path, ancestors| {
        events.push([n.name.value, n.alias?.value, key, parent.len(), path,
          ancestors.map(|a| if type_of(a)=="array" { "[]" } else { a.kind })]);
      },
      FragmentSpread: |n| events.push("..." + n.name.value)
    }); events
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      "F",
      [
        "name",
        "label",
        0,
        1,
        ["definitions", 0, "selectionSet", "selections", 0],
        ["Document", "[]", "FragmentDefinition", "SelectionSet"]
      ],
      "Q",
      [
        "me",
        null,
        0,
        1,
        ["definitions", 1, "selectionSet", "selections", 0],
        ["Document", "[]", "OperationDefinition", "SelectionSet"]
      ],
      "...F",
      "...F"
    ])
  );
}

#[test]
fn print_ast_round_trips_the_edited_tree_and_individual_subtrees() {
  let result = run(
    r#"
    let doc = parse(`query Profile($id: ID!) { item: user(id: $id) { ...F } } fragment F on User { name email }`);
    let edited = visit(doc, #{Field: |f| if f.name.value == "email" { REMOVE } else { () }});
    let source = print_ast(edited);
    [validate(source), source.contains("email"), print_ast(doc).contains("email"),
     print_ast(edited.definitions[0].selectionSet.selections[0]),
     print_ast(edited.definitions[1]), print_ast(edited.definitions[0].variableDefinitions[0].type)]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      [],
      false,
      true,
      "item: user(id: $id) {\n  ...F\n}",
      "fragment F on User {\n  name\n}",
      "ID!"
    ])
  );
}

#[test]
fn print_ast_keeps_block_strings_and_escapes_control_characters() {
  let result = run(
    r#"
    let doc=parse(`{ me {
      a: name @mock(hint: """  leading spaces""")
      b: name @mock(hint: """one
        two \""" three
      """)
      c: name @mock(hint: "\u007F")
    } }`);
    let ast=visit(doc,#{});
    let printed=print_ast(ast);
    [ast,visit(parse(printed),#{}),printed==print_ast(doc),printed.contains(`\u007F`)]
  "#,
  )
  .result
  .unwrap();
  assert_eq!(result[0], result[1]);
  assert_eq!(result[2], true);
  assert_eq!(result[3], true);
}

#[test]
fn print_ast_preserves_definition_order_and_operation_kinds() {
  let schema=to_schema_with_mock_directive("input Input { n: Int } type Query { q: Int } type Mutation { m(items: [Input]): Int } type Subscription { s: Int }").unwrap();
  let mut engine = ScriptRuntime::new(schema);
  for src in [
    "query @mock { ... { q } }",
    "fragment F on Mutation { m(items: [{}]) } mutation M { ...F } subscription S { s }",
    "mutation { m(items: []) }",
  ] {
    let result = engine.execute(&format!(r#"let doc=parse(`{src}`); let ast=visit(doc,#{{}}); [ast,visit(parse(print_ast(doc)),#{{}}),print_ast(doc)==print_ast(ast)]"#)).result.unwrap();
    assert_eq!(result[0], result[1]);
    assert_eq!(result[2], true);
  }
}

#[test]
fn print_ast_preserves_literal_values_directives_and_wrapped_types() {
  let schema = to_schema_with_mock_directive("enum Sort { ASC DESC } input Options { text: String, sort: Sort, flag: Boolean, score: Float, n: Int } type Query { search(filters: [[Options!]!]!): String }").unwrap();
  let result = ScriptRuntime::new(schema).execute(r#"
    let doc = parse(`query Q($fs: [[Options!]!]! = [[{text:"a\"b\\c\n",sort:DESC,flag:false,score:-1.25e+4,n:-2},{text:null}]]) { ... on Query { search(filters: $fs) @skip(if: false) } }`);
    let ast = visit(doc, #{});
    let printed = print_ast(ast);
    [ast,visit(parse(printed), #{}),validate(print_ast(doc))]
  "#).result.unwrap();
  assert_eq!(result[0], result[1]);
  assert_eq!(result[2], json!([]));
}

#[test]
fn print_ast_rejects_malformed_edits_but_leaves_schema_checks_to_validate() {
  for script in [
    r#"print_ast(#{kind:"Name",value:"x y"})"#,
    r#"print_ast(#{kind:"IntValue",value:"1.0"})"#,
    r#"print_ast(#{kind:"Field"})"#,
    r#"print_ast(#{kind:"Field",name:#{kind:"IntValue",value:"1"}})"#,
    r#"print_ast(#{kind:"FragmentSpread",name:#{kind:"Name",value:"on"}})"#,
    r#"print_ast(#{kind:"NonNullType", type: #{kind:"NonNullType"}})"#,
    r#"print_ast(#{kind:"StringValue",value:"x",block:1})"#,
    r#"print_ast(visit(parse("{me{name}}"),#{Field:|f| REMOVE}))"#,
    r#"print_ast(visit(parse("{me{name}}"),#{Field:|f| 42}))"#,
  ] {
    assert!(run(script).result.unwrap_err().contains("print_ast:"), "{script}");
  }
  let result =
    run(r#"let edited=visit(parse("{me{id}}"),#{Name: |n| {n.value="absent";n}});validate(print_ast(edited))"#);
  assert!(result.result.unwrap()[0].as_str().unwrap().contains("absent"));
}

#[test]
fn syntax_visitor_controls_dispatch_and_skips_leaf_selection_sets() {
  let output = run(
    r#"
    let events = [];
    visit(parse("{ me { name } topProducts { id } recommendedProducts { id } }"), #{
      enter: |n| events.push(n.kind), leave: |n| events.push("/" + n.kind),
      Field: #{enter: |n| {events.push(n.name.value); if n.name.value=="me" {false} else {()}},
               leave: |n| {events.push("/" + n.name.value); if n.name.value=="id" {BREAK} else {()}}},
      Name: |n| events.push(n.value)
    }); events
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      "Document",
      "OperationDefinition",
      "SelectionSet",
      "me",
      "topProducts",
      "topProducts",
      "SelectionSet",
      "id",
      "id",
      "/id"
    ])
  );
}

#[test]
fn syntax_visitor_edits_a_copy_and_can_reduce_the_result() {
  let output = run(
    r#"
    let doc = parse("{ me { name id username } }");
    let edited = visit(doc, #{
      Field: |f| { if f.name.value == "id" { REMOVE } else { () } },
      Name: |n, k, parent| { if k == "name" && parent.kind == "Field" && n.value == "name" { n.value = "email"; n } else { () } }
    });
    let names = [];
    visit(doc, #{Field: |f| names.push(f.name.value)});
    let reduced = visit(edited, #{Field: #{leave: |f| if f.selectionSet == () { f.name.value } else {f.selectionSet.selections}}});
    [names, reduced.definitions[0].selectionSet.selections[0]]
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([["me", "name", "id", "username"], ["email", "username"]])
  );
}

#[test]
fn syntax_visitor_break_preserves_the_last_pending_edit_and_does_not_unwind_callbacks() {
  let output = run(
    r#"
    let doc = parse("{me{id name username}}");
    let visitor = #{};
    visitor[Kind.FIELD] = |node| {
      if node.name.value == "id" { 42 }
      else if node.name.value == "username" { BREAK }
      else { () }
    };
    visitor.leave = |n| { if n.kind == Kind.OPERATION_DEFINITION { print("left"); } };
    visit(doc, visitor)
  "#,
  );
  assert_eq!(output.result.unwrap(), json!(42));
  assert!(output.logs.is_empty());
}

#[test]
fn syntax_visitor_exposes_variable_types_and_nested_literal_keys() {
  let schema = to_schema_with_mock_directive(
    "input Filter { count: Int, enabled: Boolean } type Query { items(by: [Filter!]!): ID }",
  )
  .unwrap();
  let result = ScriptRuntime::new(schema).execute(
    r#"
    let doc=parse(`query Q($f:[Filter!]! = [{count:2,enabled:true}]) { items(by:$f) }`);
    let kinds=[]; let values=[];
    visit(doc, #{enter: |n| kinds.push(n.kind), ObjectField: |n|values.push([n.name.value,n.value.value])});
    [kinds,values]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      [
        "Document",
        "OperationDefinition",
        "Name",
        "VariableDefinition",
        "Variable",
        "Name",
        "NonNullType",
        "ListType",
        "NonNullType",
        "NamedType",
        "Name",
        "ListValue",
        "ObjectValue",
        "Name",
        "IntValue",
        "Name",
        "BooleanValue",
        "SelectionSet",
        "Field",
        "Name",
        "Argument",
        "Name",
        "Variable",
        "Name"
      ],
      [["count", "2"], ["enabled", true]]
    ])
  );
}

#[test]
fn syntax_visitor_supports_custom_child_keys_and_rejects_mixed_modes() {
  let result = run(
    r#"
    let doc=parse("{me{name}}"); let names=[];
    visit(doc, #{Field: |f| names.push(f.name.value)},
      #{Document:["definitions"],OperationDefinition:["selectionSet"],SelectionSet:["selections"]});
    names
  "#,
  );
  assert_eq!(result.result.unwrap(), json!(["me"]));
  for visitor in [
    "#{Field: |n| (), field: |n| ()}",
    "#{Field: #{enetr: |n| ()}}",
    "#{Feild: |n| ()}",
  ] {
    let result = run(&format!(r#"visit(parse("{{me{{id}}}}"),{visitor})"#));
    assert!(result.result.unwrap_err().contains("visit:"));
  }
}

#[test]
fn visits_typed_nodes_in_source_order_including_repeated_fragments() {
  let output = run(
    r#"
    let doc = parse(`query Q($id: ID!) { user(id: $id) { ...F ... on User { ...F } } }
                     fragment F on User { label: name @mock }`);
    let events = [doc.operations[0].name, doc.fragments[0].type_condition];
    visit(doc, #{
      enter: |n| { if type_of(n) == "Type" { events.push(n.text); } },
      field: #{ enter: |f| { events.push(f.response_key); }, leave: |f| { events.push(f.return_type); } },
      argument: |a| { events.push(a.value.text); },
      directive: |d| { events.push(d.name); }
    });
    events
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      "Q", "User", "ID!", "user", "$id", "label", "mock", "String", "label", "mock", "String", "User"
    ])
  );
}

#[test]
fn search_schema_returns_native_definitions_and_compact_json() {
  let schema = to_schema_with_mock_directive(
    r#"
    enum Status { NEW DONE }
    input Filter { state: Status }
    type Query { projects(by: Filter): [Project!]! }
    type Project { licenseInfo: License, forks: [Project!]! }
    "Permissions to reuse this project" type License { title: String }
  "#,
  )
  .unwrap();
  let mut mode = ScriptRuntime::new(schema);
  let result = mode
    .execute(
      r#"
    let f = search_schema("Project.licenseInfo", #{kinds:["field"], limit:1})[0];
    let t = search_schema("reuse permissions", #{kinds:["object"]})[0];
    [search_schema("unrelatedword"), type_of(f), f.name, f.definition.type.named_type,
      get_fields(t.definition)[0].name, t.description, #{hit: f},
      search_schema("state", #{kinds:["input_field"]})]
  "#,
    )
    .result
    .unwrap();
  assert_eq!(
    result,
    json!([[], "SearchResult", "licenseInfo", "License", "title", "Permissions to reuse this project",
      {"hit":{"coordinate":"Project.licenseInfo","kind":"field","signature":"licenseInfo: License"}},
      [{"coordinate":"Filter.state","kind":"input_field","signature":"state: Status"}]
    ])
  );
  assert!(
    mode
      .execute(r#"search_schema("Project")[0].definition"#)
      .result
      .is_err()
  );
}

#[test]
fn search_schema_round_trips_all_coordinate_kinds_and_excludes_injected_definitions() {
  let schema = to_schema_with_mock_directive(
    r#"
    scalar Timestamp
    directive @tag(label: String) on FIELD
    interface Node { id: ID! }
    enum Status { ACTIVE }
    input Filter { state: Status }
    type User implements Node { id: ID! }
    union Result = User
    type Query { search(by: Filter): Result }
  "#,
  )
  .unwrap();
  let mut engine = ScriptRuntime::new(schema);
  let cases = [
    ("Timestamp", "scalar"),
    ("User", "object"),
    ("Node", "interface"),
    ("Result", "union"),
    ("Status", "enum"),
    ("Filter", "input_object"),
    ("Node.id", "field"),
    ("Query.search(by:)", "argument"),
    ("Filter.state", "input_field"),
    ("Status.ACTIVE", "enum_value"),
    ("@tag", "directive"),
    ("@tag(label:)", "directive_argument"),
  ];
  assert_eq!(cases.map(|(_, kind)| kind), crate::codemode::registrar::SEARCH_KINDS);
  for (coordinate, kind) in cases {
    let code = format!(
      r#"
        let h = search_schema("{coordinate}")[0];
        let exact = resolve_schema_coordinate(h.coordinate);
        let filtered = search_schema("{coordinate}", #{{kinds:["{kind}"]}})[0];
        [h.coordinate, h.kind, type_of(h.definition) == type_of(exact), filtered.coordinate]
      "#
    );
    assert_eq!(
      engine.execute(&code).result.unwrap(),
      json!([coordinate, kind, true, coordinate])
    );
  }
  let results = engine
    .execute(r#"search_schema("__Type @mock", #{limit:50}).map(|r|r.coordinate)"#)
    .result
    .unwrap();
  assert!(
    !results
      .as_array()
      .unwrap()
      .iter()
      .filter_map(|c| c.as_str())
      .any(|c| c.starts_with("__") || c.starts_with("@mock"))
  );
}

#[test]
fn search_schema_caps_results_and_rejects_invalid_options() {
  let fields = (0..80)
    .map(|i| format!("item{i}Record: String"))
    .collect::<Vec<_>>()
    .join(" ");
  let schema = to_schema_with_mock_directive(&format!("type Query {{ {fields} }}")).unwrap();
  let mut engine = ScriptRuntime::new(schema);
  // Both the default and maximum limits must truncate the 80 matching fields.
  let counts = engine.execute(r#"[search_schema("record").len(), search_schema("record", #{limit:50}).len()]"#);
  assert_eq!(counts.result.unwrap(), json!([10, 50]));
  let batch =
    engine.execute(r#"[search_schema(["record"]).len(), search_schema(["item","record"], #{limit:1}).len()]"#);
  assert_eq!(batch.result.unwrap(), json!([10, 1]));
  let error = engine
    .execute(r#"search_schema("item", #{hints:["record"]})"#)
    .result
    .unwrap_err();
  assert!(
    error.contains("search_schema: unknown option `hints`; use kinds, limit, on or fuzzy"),
    "{error}"
  );
  for code in [
    r#"search_schema("  ")"#,
    r#"search_schema([])"#,
    r#"search_schema(["field", "  "])"#,
    r#"search_schema(["field", 2])"#,
    r#"search_schema(["a", "a", "a", "a", "a"])"#,
    r#"let s="é";for i in 0..8 {s+=s;}search_schema(["a",s])"#,
    r#"search_schema("q",#{kinds:["feild"]})"#,
    r#"search_schema("q",#{kinds:"field"})"#,
    r#"search_schema("q",#{kinds:[]})"#,
    r#"search_schema("q",#{limit:0})"#,
    r#"search_schema("q",#{limit:51})"#,
    r#"search_schema("q",#{limit:true})"#,
    r#"search_schema("q",#{typo:10})"#,
    r#"let s="x";for i in 0..9{s+=s;}search_schema(s)"#,
  ] {
    assert!(
      engine.execute(code).result.unwrap_err().contains("search_schema:"),
      "{code}"
    );
  }
  assert!(
    engine
      .execute(r#"search_schema(`name: "***" OR (record NOT ^)`)"#)
      .result
      .is_ok()
  );
}

#[test]
fn coordinates_resolve_to_native_definitions_and_invert_references() {
  let schema = to_schema_with_mock_directive(
    r#"
    directive @pick(by: Mode = FULL) on FIELD
    enum Mode { FULL QUICK @deprecated(reason: "Use FULL") }
    input Filter { mode: Mode }
    type Query { search(mode: Mode, filter: Filter): Mode }
  "#,
  )
  .unwrap();
  let mut engine = ScriptRuntime::new(schema);
  let result = engine.execute(
    r#"
    let r = get_references("Mode");
    let coords = r.fields + r.arguments + r.input_fields + r.directive_arguments;
    [resolve_schema_coordinate("Mode").kind, resolve_schema_coordinate("@pick").name,
     resolve_schema_coordinate("Mode.QUICK").deprecation_reason,
     coords.map(|c| resolve_schema_coordinate(c).signature)]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([
      "enum",
      "pick",
      "Use FULL",
      [
        "search(mode: Mode, filter: Filter): Mode",
        "mode: Mode",
        "mode: Mode",
        "by: Mode = FULL"
      ]
    ])
  );
  for bad in [
    "Query.search(mode)",
    "query.search",
    "Filter.unknown",
    "@pick(missing:)",
  ] {
    let error = engine
      .execute(&format!(r#"resolve_schema_coordinate("{bad}")"#))
      .result
      .unwrap_err();
    assert!(error.contains(bad), "{error}");
  }
}

#[test]
fn input_types_accepts_directives_and_individual_input_coordinates() {
  let schema = to_schema_with_mock_directive(
    "input Filter { child: Nested } input Nested { id: ID }
    directive @pick(filter: Filter) on FIELD interface Catalog { search(by: Filter): ID }
    type Query implements Catalog { search(by: Filter): ID }",
  )
  .unwrap();
  let mut engine = ScriptRuntime::new(schema);
  let output = engine.execute(
    r#"
    ["@pick", "@pick(filter:)", "Filter.child", "Catalog.search(by:)", "@skip(if:)"].map(|c|
      get_input_types(resolve_schema_coordinate(c)).map(|t|t.name))
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      ["Filter", "Nested", "ID"],
      ["Filter", "Nested", "ID"],
      ["Nested", "ID"],
      ["Filter", "Nested", "ID"],
      ["Boolean"]
    ])
  );
  assert!(
    engine
      .execute(r#"get_input_types("Query.search")"#)
      .result
      .unwrap_err()
      .contains("resolve_schema_coordinate")
  );
}

#[test]
fn input_types_unwrap_and_deduplicate_recursive_arguments_in_breadth_first_order() {
  let schema = to_schema_with_mock_directive(
    "
    enum Mode { FULL }
    input Filter { next: [Filter!] other: Other mode: Mode }
    input Other { parent: Filter labels: [String!]! }
    type Query { search(filter: [[Filter!]!]!, first: Int = 5, more: Filter): ID ping: Boolean }
  ",
  )
  .unwrap();
  let result = ScriptRuntime::new(schema).execute(
    r#"
    [get_input_types(resolve_schema_coordinate("Query.search")).map(|t| t.name),
     get_input_types(get_field(get_type("Query"), "ping")),
     get_root_fields_by_pattern("").query.filter(|f| get_input_types(f).some(|t| t.name == "Other")).map(|f| f.name)]
  "#,
  );
  assert_eq!(
    result.result.unwrap(),
    json!([["Filter", "Int", "Other", "Mode", "String"], [], ["search"]])
  );
}

#[test]
fn references_unwrap_lists_and_group_direct_coordinates_without_leaking_mutations() {
  let schema = to_schema_with_mock_directive(
    "directive @test(value: ID!) on FIELD
    type Query { ids(values: [ID!], filter: Filter): [ID!]! } input Filter { id: ID } type Unused { ok: Boolean }",
  )
  .unwrap();
  let mut mode = ScriptRuntime::new(schema);
  let output = mode.execute(
    r#"let r = get_references("ID"); r.fields.clear(); [get_references("ID"), get_references("Unused").fields]"#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([{"fields":["Query.ids"],"arguments":["Query.ids(values:)"],"input_fields":["Filter.id"],"directive_arguments":["@test(value:)"]},[]])
  );
  assert!(mode.execute(r#"get_references("Typo")"#).result.is_err());
}

#[test]
fn shortest_path_counts_fields_not_fragments_and_handles_cycles() {
  let schema = to_schema_with_mock_directive(
    "schema {query: Root}
    type Root { long: Detour hits: [Hit!]! node: Node }
    type Detour { again: Root end: Item }
    union Hit = Item | Other
    interface Node { id: ID! }
    type Item implements Node { id: ID! }
    type Other { next: Other }",
  )
  .unwrap();
  let mut mode = ScriptRuntime::new(schema);
  let answer = mode.execute(
    r#"[shortest_path("Root","Item"), shortest_path("Node","Item"),
     shortest_path("Other","Root"), shortest_path("Item","Item")]"#,
  );
  assert_eq!(
    answer.result.unwrap(),
    json!([["hits", "... on Item"], ["... on Item"], null, []])
  );
  assert!(mode.execute(r#"shortest_path("X","X")"#).result.is_err());
}

#[test]
fn shortest_path_prefers_a_direct_field_over_an_equally_short_refinement() {
  let schema = to_schema_with_mock_directive(
    "type Query { a: Result node: Node fallback: Other }
    union Result = Item | Other interface Node { id: ID! }
    type Item implements Node { id: ID! } type Other { name: String }",
  )
  .unwrap();
  let result = ScriptRuntime::new(schema).execute(r#"[shortest_path("Query","Node"),shortest_path("Query","Other")]"#);
  assert_eq!(result.result.unwrap(), json!([["node"], ["fallback"]]));
}

#[test]
fn abstract_targets_may_overlap_but_paths_cannot_switch_runtime_objects() {
  let schema = to_schema_with_mock_directive(
    "type Query { item: Resource }
    interface Resource { id: ID! }
    interface Named implements Resource { id: ID! label: String }
    type Item implements Named & Resource { id: ID! label: String }
    type Other { name: String } union Result = Item | Other",
  )
  .unwrap();
  let answer = ScriptRuntime::new(schema).execute(
    r#"
    parse(`{ item { ... on Named { label } ... on Result { __typename } } }`);
    [shortest_path("Query","Named"), shortest_path("Resource","Result"),
     shortest_path("Item","Resource"), shortest_path("Resource","Other")]
  "#,
  );
  assert_eq!(
    answer.result.unwrap(),
    json!([["item", "... on Named"], ["... on Result"], ["... on Resource"], null])
  );
}

#[test]
fn visitor_resolves_field_definitions_within_fragments_and_reports_bad_returns() {
  let output = run(
    r#"
    let events = [];
    visit(parse(`{ node(id: "1") { ... on User { ...F } } } fragment F on User { label: name }`), #{
      inline_fragment: |f| events.push([f.enclosing_type, f.parent_type]),
      field: |f| events.push([f.parent_type, f.response_key, f.definition.signature])
    }); events
  "#,
  );
  assert_eq!(
    output.result.unwrap(),
    json!([
      ["Query", "node", "node(id: ID!): Node"],
      ["Node", "User"],
      ["User", "label", "name: String"]
    ])
  );
  let leaves = run(
    r#"let s = []; visit(parse("{ me { name } }"), #{field: #{enter: |f| s.push(f.name), leave: |f| s.pop()}}); s"#,
  );
  assert_eq!(leaves.result.unwrap(), json!([]));
  let error = run(r#"visit(parse("{ me { name } }"), #{field: |f| 123})"#)
    .result
    .unwrap_err();
  assert!(error.contains("field.enter") && error.contains("`()`"), "{error}");
}

#[test]
fn validate_returns_compact_errors_including_input_validation() {
  let schema = to_schema_with_mock_directive("input In { n: Int! } type Query { f(in: In): Int }").unwrap();
  let output=ScriptRuntime::new(schema).execute(r#"
    [validate("{ f }"),validate("{ missing }"),validate("query Q($v:Int){ f(in:{n:$v}) }"),validate("{ f(in:{n:1,n:2}) }"),validate("{")]
  "#).result.unwrap();
  assert_eq!(output[0], json!([]));
  for (index, expected) in [
    (1, "missing"),
    (2, "expected Int!"),
    (3, "Duplicate input field"),
    (4, "syntax"),
  ] {
    let message = output[index][0].as_str().unwrap();
    assert!(message.contains(expected) && !message.contains('\n'), "{message}");
  }
}

#[test]
fn visitor_can_skip_a_subtree_then_stop_without_leaving() {
  let output = run(
    r#"
    let doc = parse("{ me { name } topProducts { id } recommendedProducts { id } }");
    visit(doc, #{ field: #{
      enter: |f| { print(f.name); if f.name == "me" { false } else { BREAK } },
      leave: |f| { print("leave"); }
    }});
  "#,
  );
  assert_eq!(output.result.unwrap(), json!(null));
  assert_eq!(output.logs, ["me", "topProducts"]);
}

#[test]
fn errors_preserve_print_output() {
  for (script, message) in [
    (r#"get_type("Missing")"#, "Missing"),
    (r#"get_field(get_type("User"), "missing")"#, "missing"),
    (r#"parse("{ missing }")"#, "missing"),
    (r#"visit(parse("{ me { name } }"), #{field: |n| 42})"#, "callbacks"),
    (r#"#{fields: get_fields(get_type("User"))}"#, "JSON-compatible"),
  ] {
    let output = run(&format!(r#"print("before"); {script}"#));
    let error = output.result.unwrap_err();
    assert!(error.contains(message), "{error}");
    assert_eq!(output.logs, ["before"]);
  }
}

#[test]
fn limits_scripts_and_log_output() {
  let size = run(r#"let s = "x"; for i in 0..21 { s += s; }"#).result.unwrap_err();
  assert!(size.contains("1048576") && size.contains("Filter"), "{size}");
  let depth = run("fn r() { r() } r()").result.unwrap_err();
  assert!(depth.contains("call depth limit") && depth.contains("loop"), "{depth}");
  let operations = run("loop {}").result.unwrap_err();
  assert!(
    operations.contains("1000000") || operations.contains("deadline"),
    "{operations}"
  );
  for script in [r#"import "file" as m;"#, r#"let f = Fn("x"); f.curry(f)"#] {
    assert!(run(script).result.is_err(), "{script}");
  }
  let output = run(r#"let s = "a"; for i in 0..16 { s += s; } print(s); print("ignored"); 1"#);
  assert_eq!(output.result.unwrap(), json!(1));
  assert_eq!(output.logs, ["logs truncated: print output exceeded 64 KiB"]);
}

fn recovery_runtime() -> ScriptRuntime {
  let schema = to_schema_with_mock_directive(
    r#"
    scalar DateTime
    directive @tag(label: String) on FIELD
    enum Status { ACTIVE INACTIVE }
    input Filter { status: Status limit: Int }
    interface Node { id: ID! }
    type User implements Node { id: ID! name: String role: String }
    type Review implements Node { id: ID! body: String }
    union SearchResult = User | Review
    type Query { user(filter: Filter): User node(id: ID!): Node search(term: String): SearchResult stamp: DateTime }
    "#,
  )
  .unwrap();
  ScriptRuntime::new(schema)
}

#[test]
fn failed_inspection_syntax_includes_a_runnable_rhai_example() {
  let mut engine = recovery_runtime();
  let error = engine
    .execute(r#"inspect_schema(["User"]).User.fields.filter(s => /name/.test(s))"#)
    .result
    .unwrap_err();
  let (diagnostic, example) = error.split_once("beyond its limit, try ").unwrap();
  assert!(diagnostic.contains("Syntax error"), "{diagnostic}");
  let filtered = engine.execute(example).result.unwrap();
  assert_eq!(filtered, json!(["name: String", "role: String"]));
  assert!(!engine.execute("1 +").result.unwrap_err().contains("inspect_schema"));
}

#[test]
fn incorrect_result_shapes_still_fail_with_a_recovery_hint() {
  let mut engine = recovery_runtime();
  for (code, hint) in [
    (r#"search_schema("user").hits"#, "search_schema returns an array"),
    (r#"search_schema("user").length"#, ".len()"),
    (r#"describe_type("User").fields[0].signature"#, "already a string"),
    (
      r#"inspect_schema(["User"]).User.fields.map(|f| f.name)"#,
      r#"get_fields("User").map(|f| f.name)"#,
    ),
    (r#"search_schema("user")[0].owner"#, "hit.coordinate"),
    (
      r#"resolve_schema_coordinate("User.name").type.named_typecaret"#,
      "t.named_type",
    ),
  ] {
    let error = engine.execute(code).result.unwrap_err();
    assert!(error.contains("Unknown property") && error.contains(hint), "{error}");
  }
}

#[test]
fn property_hints_map_wrong_extended_type_properties_to_real_lookups() {
  let mut engine = recovery_runtime();
  for (broken, expected, working) in [
    (
      r#"get_type("DateTime").fields"#,
      "get_fields(get_type(\"User\")).map(|f| f.signature)",
      r#"get_fields(get_type("DateTime")).map(|f| f.signature)"#,
    ),
    (
      r#"get_type("User").fields"#,
      "get_fields(get_type(\"User\")).map(|f| f.signature)",
      r#"get_fields(get_type("User")).map(|f| f.signature)"#,
    ),
    (
      r#"get_type("Node").fields"#,
      "get_fields(get_type(\"User\")).map(|f| f.signature)",
      r#"get_fields(get_type("Node")).map(|f| f.signature)"#,
    ),
    (
      r#"get_type("SearchResult").definition"#,
      "get_implementations",
      r#"get_implementations(get_type("SearchResult")).map(|t| t.name)"#,
    ),
    (
      r#"get_type("Status").enumValues"#,
      "get_values(get_type(\"Status\")).map(|v| v.value)",
      r#"get_values(get_type("Status")).map(|v| v.value)"#,
    ),
    (
      r#"get_type("Status").values"#,
      "get_values(get_type(\"Status\")).map(|v| v.value)",
      r#"get_values(get_type("Status")).map(|v| v.value)"#,
    ),
    (
      r#"get_type("Filter").inputFields"#,
      "get_input_fields(get_type(\"Filter\")).map(|f| f.signature)",
      r#"get_input_fields(get_type("Filter")).map(|f| f.signature)"#,
    ),
  ] {
    let error = engine.execute(broken).result.unwrap_err();
    assert!(
      error.contains("Unknown property") && error.contains(expected),
      "{broken}: {error}"
    );
    assert!(engine.execute(working).result.is_ok(), "{working}");
  }
  let sdl = engine.execute(r#"get_type("Node").sdl"#).result.unwrap();
  assert!(sdl.as_str().unwrap().contains("interface Node"));
  for name in ["get_implementations", "get_possible_types"] {
    let implementations = engine
      .execute(&format!(r#"{name}(get_type("Node")).map(|t| t.name)"#))
      .result
      .unwrap();
    let names = implementations.as_array().unwrap();
    assert!(
      names.contains(&json!("User")) && names.contains(&json!("Review")),
      "{name}: {implementations}"
    );
  }
}

#[test]
fn function_hints_map_string_arguments_and_guessed_names_to_real_functions() {
  let mut engine = recovery_runtime();
  for (broken, expected, working) in [
    (
      r#"get_input_types("Query.user")"#,
      "resolve_schema_coordinate(\"Query.search\")",
      r#"get_input_types(resolve_schema_coordinate("Query.user")).map(|t| t.name)"#,
    ),
    (
      r#"get_implementations("Node")"#,
      "get_implementations(get_type(\"Node\")).map(|t| t.name)",
      r#"get_implementations(get_type("Node")).map(|t| t.name)"#,
    ),
    (
      r#"get_possible_types("Node")"#,
      "get_possible_types(get_type(\"Node\")).map(|t| t.name)",
      r#"get_possible_types(get_type("Node")).map(|t| t.name)"#,
    ),
    (
      r#"get_values(5)"#,
      "get_values(\"Status\").map(|v| v.value)",
      r#"get_values("Status").map(|v| v.value)"#,
    ),
    (
      r#"get_input_fields(5)"#,
      "get_input_fields(\"Filter\").map(|f| f.signature)",
      r#"get_input_fields("Filter").map(|f| f.signature)"#,
    ),
    (
      r#"get_enum_values(get_type("Status"))"#,
      "get_values(get_type(\"Status\")).map(|v| v.value)",
      r#"get_values(get_type("Status")).map(|v| v.value)"#,
    ),
    (r#""ABC".to_lowercase()"#, "\"ABC\".to_lower()", r#""ABC".to_lower()"#),
    (r#""ABC".toLowerCase()"#, ".to_lower()", r#""ABC".to_lower()"#),
    (
      r#""User.name".startsWith("User.")"#,
      ".starts_with(",
      r#""User.name".starts_with("User.")"#,
    ),
    (
      r#"let q = "{ bad }"; q = q.replace("bad", "__typename"); validate(q)"#,
      "in place",
      r#"let q = "{ bad }"; q.replace("bad", "__typename"); validate(q)"#,
    ),
    ("[1, 2].slice(0, 1)", ".extract(offset, count)", "[1, 2].extract(0, 1)"),
  ] {
    let error = engine.execute(broken).result.unwrap_err();
    assert!(error.contains(expected), "{broken}: {error}");
    assert!(engine.execute(working).result.is_ok(), "{working}");
  }
  assert_eq!(engine.execute(r#""ABC".to_lower()"#).result.unwrap(), json!("abc"));
  assert_eq!(engine.execute("[1,2].extract(0,1).len()").result.unwrap(), json!(1));
  assert_eq!(
    engine
      .execute(r#"get_input_types(resolve_schema_coordinate("Query.user")).map(|t| t.name)"#)
      .result
      .unwrap(),
    json!(["Filter", "Status", "Int"])
  );
}

#[test]
fn member_getters_accept_a_type_or_its_name() {
  let mut engine = recovery_runtime();
  let result = engine
    .execute(
      r#"[get_input_fields("Filter").map(|f| f.signature) == get_input_fields(get_type("Filter")).map(|f| f.signature),
        get_values("Status").map(|v| v.value), get_values("User")]"#,
    )
    .result
    .unwrap();
  assert_eq!(result, json!([true, ["ACTIVE", "INACTIVE"], []]));
  for name in ["get_input_fields", "get_values"] {
    let error = engine.execute(&format!(r#"{name}("Missing")"#)).result.unwrap_err();
    assert!(
      error.contains(&format!("{name}: schema has no type named `Missing`")),
      "{error}"
    );
  }
}

#[test]
fn search_kind_aliases_map_to_canonical_kinds() {
  let mut engine = recovery_runtime();
  for (query, kind, canonical) in [
    ("User", "type", "object"),
    ("Filter", "input", "input_object"),
    ("Status.ACTIVE", "enumValue", "enum_value"),
  ] {
    let result = engine
      .execute(&format!(
        r#"let hits = search_schema("{query}", #{{kinds:["{kind}"]}}); let canonical = search_schema("{query}", #{{kinds:["{canonical}"]}}); [hits.len() > 0, hits.map(|h| h.coordinate) == canonical.map(|h| h.coordinate)]"#
      ))
      .result
      .unwrap();
    assert_eq!(result, json!([true, true]), "{kind}");
  }
}

#[test]
fn return_hints_map_each_graphql_node_kind_to_json_values() {
  let mut engine = recovery_runtime();
  for (broken, expected, working, expected_result) in [
    (
      r#"get_type("User")"#,
      "For an ExtendedType use t.name, t.kind, t.sdl, get_fields(t).map(|f| f.signature), get_input_fields(t).map(|f| f.signature), get_values(t).map(|v| v.value) or get_implementations(t).map(|t| t.name)",
      r#"get_type("User").name"#,
      json!("User"),
    ),
    (
      r#"[get_type("Status").name, get_type("Status")]"#,
      "For an ExtendedType",
      r#"get_values(get_type("Status")).map(|v| v.value)"#,
      json!(["ACTIVE", "INACTIVE"]),
    ),
    (
      r#"get_fields(get_type("User"))"#,
      "For a FieldDefinition use f.signature or f.name",
      r#"get_fields(get_type("User")).map(|f| f.signature)"#,
      json!(["id: ID!", "name: String", "role: String"]),
    ),
    (
      r#"get_input_fields(get_type("Filter"))"#,
      "For an InputValueDefinition use a.signature or a.name",
      r#"get_input_fields(get_type("Filter")).map(|f| f.signature)"#,
      json!(["status: Status", "limit: Int"]),
    ),
    (
      r#"get_values(get_type("Status"))"#,
      "For an EnumValueDefinition use v.value",
      r#"get_values(get_type("Status")).map(|v| v.value)"#,
      json!(["ACTIVE", "INACTIVE"]),
    ),
    (
      r#"get_directive_definitions_by_pattern("tag")"#,
      "For a DirectiveDefinition use d.name, d.locations or d.arguments.map(|a| a.signature)",
      r#"get_directive_definitions_by_pattern("tag").map(|d| d.name)"#,
      json!(["tag"]),
    ),
    (
      r#"get_fields(get_type("User"))[0].type"#,
      "For a Type use t.text, t.named_type or t.type_kind",
      r#"get_fields(get_type("User"))[0].type.text"#,
      json!("ID!"),
    ),
    (
      r#"parse("{ user { id } }")"#,
      "Use print_ast(doc), visit(doc, #{}) or validate(source)",
      r#"validate("{ user { id } }")"#,
      json!([]),
    ),
  ] {
    let error = engine.execute(broken).result.unwrap_err();
    assert!(
      error.contains("Return JSON-compatible values") && error.contains(expected),
      "{broken}: {error}"
    );
    assert_eq!(engine.execute(working).result.unwrap(), expected_result, "{working}");
  }
  let printed = engine.execute(r#"print_ast(parse("{ user { id } }"))"#).result.unwrap();
  assert!(printed.as_str().unwrap().contains("user"));
}
