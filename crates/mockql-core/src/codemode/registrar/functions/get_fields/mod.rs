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

mod definition;

use super::get_type::lookup_type;
use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use apollo_compiler::validation::Valid;
pub(super) use definition::{connection, fields, matching_fields};
use rhai::{FuncRegistration, Module};
use std::rc::Rc;

pub(super) fn register(module: &mut Module, schema: &Rc<Valid<Schema>>) {
  FuncRegistration::new("get_fields")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "[FieldDefinition]"])
    .with_comments(["/// List fields of an object or interface, otherwise []. Example: get_fields(get_type(\"User\")).map(|f| f.signature)"])
    .set_into_module(module, |ty: &mut ExtendedType| definition::get_fields(ty));
  let fields_schema = Rc::clone(schema);
  FuncRegistration::new("get_fields")
    .in_global_namespace()
    .with_params_info(["name: String", "[FieldDefinition]"])
    .with_comments(["/// Same as get_fields(get_type(name)). Throws for unknown types. Example: get_fields(\"User\").map(|f| f.signature)"])
    .set_into_module(module, move |name: &str| {
      definition::get_fields_by_name(&fields_schema, name)
    });
  FuncRegistration::new("get_field")
    .in_global_namespace()
    .with_params_info(["t: ExtendedType", "name: String", "FieldDefinition"])
    .with_comments(["/// Look up a field by exact name on an object or interface. Throws if the field is missing."])
    .set_into_module(module, |ty: &mut ExtendedType, name: &str| {
      definition::get_field(ty, name)
    });
  let schema = Rc::clone(schema);
  FuncRegistration::new("get_field")
    .in_global_namespace()
    .with_params_info(["owner: String", "name: String", "FieldDefinition"])
    .with_comments(["/// Same as get_field(get_type(owner), name). Example: get_field(\"User\", \"name\").signature"])
    .set_into_module(module, move |owner: &str, name: &str| {
      definition::get_field(lookup_type(&schema, "get_field", owner)?, name)
    });
}

#[test]
fn field_by_owner_name_returns_the_same_native_definition_and_preserves_errors() {
  let schema = crate::to_schema_with_mock_directive("type Query { user(id: ID!): String }").unwrap();
  let mut runtime = crate::codemode::ScriptRuntime::new(schema);
  let output = runtime.execute(
    r#"let field = get_field("Query", "user");
       [field.signature == get_field(get_type("Query"), "user").signature, field.arguments[0].signature]"#,
  );
  assert_eq!(output.result.unwrap(), serde_json::json!([true, "id: ID!"]));
  for (owner, field, expected) in [
    ("query", "user", "did you mean `Query`"),
    ("Query", "User", "no field named `User`"),
  ] {
    let code = format!(r#"get_field("{owner}", "{field}")"#);
    let error = runtime.execute(&code).result.unwrap_err();
    assert!(error.contains("get_field") && error.contains(expected), "{error}");
  }
}

pub(super) const VIEWER_FIELDS: [&str; 3] = ["viewer", "currentUser", "me"];

pub(super) fn refers_to_viewer(word: &str) -> bool {
  matches!(word, "my" | "me" | "mine" | "i" | "viewer" | "whoami")
}

/// Common display fields on wide records, useful even if the user only named the record.
pub(super) fn is_label(name: &str) -> bool {
  const LABELS: &[&str] = &[
    "title",
    "user",
    "author",
    "owner",
    "assignee",
    "login",
    "username",
    "state",
    "status",
    "number",
    "type",
    "identifier",
    "body",
    "createdAt",
    "description",
  ];

  name.starts_with("name") || name.ends_with("Name") || name.ends_with("Date") || LABELS.contains(&name)
}
