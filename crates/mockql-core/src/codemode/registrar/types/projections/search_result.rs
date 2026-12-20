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

//! Keep the native definition available to Rhai, but return only compact evidence as JSON.

use super::super::optional;
use super::super::schema::{directive_signature, field_signature, input_signature, native_definition, type_signature};
use crate::codemode::registrar::SEARCH_KINDS;
use apollo_compiler::coordinate::SchemaCoordinateLookup as Lookup;
use apollo_compiler::{Name, Node};
use rhai::{Dynamic, FuncRegistration, ImmutableString, Map, Module};

pub(in crate::codemode::registrar) const REFERENCE_KINDS: &[&str] =
  &["field", "argument", "input_field", "directive_argument"];

#[derive(Clone)]
struct Projection {
  coordinate: ImmutableString,
  kind: &'static str,
  name: Name,
  signature: ImmutableString,
  description: Option<Node<str>>,
  definition: Dynamic,
}

impl Projection {
  fn try_new(caller: &str, coordinate: String, kind: &'static str, element: Lookup<'_>) -> Result<Self, String> {
    let unsupported = || format!("{caller}: unsupported coordinate `{coordinate}`");
    let (name, signature, description) = match element {
      Lookup::Type(t) => (t.name(), type_signature(t), t.description()),
      Lookup::Field(f) => (&f.name, field_signature(f), f.description.as_ref()),
      Lookup::InputField(i) => (&i.name, input_signature(i), i.description.as_ref()),
      Lookup::Argument(a) => (&a.name, input_signature(a), a.description.as_ref()),
      Lookup::EnumValue(v) => (&v.value, v.value.to_string(), v.description.as_ref()),
      Lookup::Directive(d) => (&d.name, directive_signature(d), d.description.as_ref()),
      _ => return Err(unsupported()),
    };
    let definition = native_definition(element).ok_or_else(unsupported)?;
    Ok(Self {
      coordinate: coordinate.into(),
      kind,
      name: name.clone(),
      signature: signature.into(),
      description: description.cloned(),
      definition,
    })
  }

  fn compact(&self) -> Map {
    Map::from_iter([
      ("coordinate".into(), self.coordinate.clone().into()),
      ("kind".into(), self.kind.into()),
      ("signature".into(), self.signature.clone().into()),
    ])
  }
}

#[derive(Clone)]
pub(in crate::codemode::registrar) struct SearchResult(Projection);

#[derive(Clone)]
pub(in crate::codemode::registrar) struct Reference(Projection);

impl SearchResult {
  pub(in crate::codemode::registrar) fn try_new(
    caller: &str,
    coordinate: String,
    kind: &'static str,
    element: Lookup<'_>,
  ) -> Result<Self, String> {
    Projection::try_new(caller, coordinate, kind, element).map(Self)
  }
}

impl Reference {
  pub(in crate::codemode::registrar) fn try_new(
    caller: &str,
    coordinate: String,
    kind: &'static str,
    element: Lookup<'_>,
  ) -> Result<Self, String> {
    if !REFERENCE_KINDS.contains(&kind) {
      return Err(format!("{caller}: unsupported reference kind `{kind}`"));
    }
    Projection::try_new(caller, coordinate, kind, element).map(Self)
  }
}

pub(in crate::codemode) fn compact_projection(value: &Dynamic) -> Option<Map> {
  if let Some(result) = value.read_lock::<SearchResult>() {
    return Some(result.0.compact());
  }
  value.read_lock::<Reference>().map(|reference| reference.0.compact())
}

impl AsRef<Projection> for SearchResult {
  fn as_ref(&self) -> &Projection {
    &self.0
  }
}

impl AsRef<Projection> for Reference {
  fn as_ref(&self) -> &Projection {
    &self.0
  }
}

fn register_getters<T: AsRef<Projection> + Clone + 'static>(
  module: &mut Module,
  parameter: &str,
  kind_info: &str,
  definition_info: &str,
) {
  FuncRegistration::new_getter("coordinate")
    .with_params_info([parameter, "String"])
    .set_into_module(module, |entry: &mut T| entry.as_ref().coordinate.clone());
  FuncRegistration::new_getter("kind")
    .with_params_info([parameter, kind_info])
    .set_into_module(module, |entry: &mut T| entry.as_ref().kind);
  FuncRegistration::new_getter("name")
    .with_params_info([parameter, "String"])
    .set_into_module(module, |entry: &mut T| entry.as_ref().name.to_string());
  FuncRegistration::new_getter("signature")
    .with_params_info([parameter, "String"])
    .set_into_module(module, |entry: &mut T| entry.as_ref().signature.clone());
  FuncRegistration::new_getter("description")
    .with_params_info([parameter, "String?"])
    .set_into_module(module, |entry: &mut T| optional(entry.as_ref().description.as_ref()));
  FuncRegistration::new_getter("definition")
    .with_params_info([parameter, definition_info])
    .set_into_module(module, |entry: &mut T| entry.as_ref().definition.clone());
}

pub(super) fn register(module: &mut Module) {
  module.set_custom_type::<SearchResult>("SearchResult");
  module.set_custom_type::<Reference>("Reference");
  let search_kinds = SEARCH_KINDS.join("|");
  let reference_kinds = REFERENCE_KINDS.join("|");
  register_getters::<SearchResult>(
    module,
    "entry: SearchResult",
    &search_kinds,
    "ExtendedType|FieldDefinition|InputValueDefinition|EnumValueDefinition|DirectiveDefinition",
  );
  register_getters::<Reference>(
    module,
    "reference: Reference",
    &reference_kinds,
    "FieldDefinition|InputValueDefinition",
  );
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn compact_directive_keeps_defaults_and_locations_without_descriptions() {
    let schema = crate::to_schema_with_mock_directive(
      r#""Directive docs" directive @tag("Argument docs" n: Int = 3) repeatable on FIELD | OBJECT
       type Query { id: ID }"#,
    )
    .unwrap();
    let definition = Lookup::Directive(&schema.directive_definitions["tag"]);
    let result = Dynamic::from(SearchResult::try_new("search_schema", "@tag".into(), "directive", definition).unwrap());
    let compact = Dynamic::from_map(compact_projection(&result).unwrap());
    assert_eq!(
      rhai::serde::from_dynamic::<serde_json::Value>(&compact).unwrap(),
      serde_json::json!({
        "coordinate": "@tag",
        "kind": "directive",
        "signature": "directive @tag(n: Int = 3) repeatable on FIELD | OBJECT"
      })
    );
  }

  #[test]
  fn reference_projection_validates_kind_and_compacts_like_search_result() {
    let schema =
      crate::to_schema_with_mock_directive(r#"directive @tag(n: Int = 3) on FIELD type Query { id: ID }"#).unwrap();
    let directive = Lookup::Directive(&schema.directive_definitions["tag"]);
    let error = Reference::try_new("find_references", "@tag".into(), "directive", directive)
      .err()
      .unwrap();
    assert_eq!(error, "find_references: unsupported reference kind `directive`");
    let argument = Lookup::Argument(&schema.directive_definitions["tag"].arguments[0]);
    let reference =
      Dynamic::from(Reference::try_new("find_references", "@tag(n:)".into(), "directive_argument", argument).unwrap());
    let compact = Dynamic::from_map(compact_projection(&reference).unwrap());
    assert_eq!(
      rhai::serde::from_dynamic::<serde_json::Value>(&compact).unwrap(),
      serde_json::json!({
        "coordinate": "@tag(n:)",
        "kind": "directive_argument",
        "signature": "n: Int = 3"
      })
    );
  }
}
