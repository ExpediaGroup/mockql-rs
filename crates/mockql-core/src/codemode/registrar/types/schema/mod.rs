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

mod directive_definition;
mod enum_value_definition;
mod extended_type;
mod field_definition;
mod input_value_definition;
pub(in crate::codemode::registrar) use extended_type::type_kind;

use apollo_compiler::Node;
use apollo_compiler::ast::{DirectiveDefinition, DirectiveList, FieldDefinition, InputValueDefinition};
use apollo_compiler::coordinate::SchemaCoordinateLookup as Lookup;
use apollo_compiler::schema::ExtendedType;
use rhai::Dynamic;
use rhai::Module;

pub(super) fn register(module: &mut Module) {
  extended_type::register(module);
  field_definition::register(module);
  input_value_definition::register(module);
  enum_value_definition::register(module);
  directive_definition::register(module);
}

fn deprecation(directives: &DirectiveList) -> Dynamic {
  directives.get("deprecated").map_or(Dynamic::UNIT, |d| {
    d.specified_argument_by_name("reason")
      .and_then(|v| v.as_str())
      .unwrap_or("No longer supported")
      .into()
  })
}

/// Exact lookups and search results expose the same native Rhai values.
pub(in crate::codemode::registrar) fn native_definition(element: Lookup<'_>) -> Option<Dynamic> {
  Some(match element {
    Lookup::Type(t) => Dynamic::from(t.clone()),
    Lookup::Field(f) => Dynamic::from(f.node.clone()),
    Lookup::InputField(f) => Dynamic::from(f.node.clone()),
    Lookup::Argument(a) => Dynamic::from(a.clone()),
    Lookup::EnumValue(v) => Dynamic::from(v.node.clone()),
    Lookup::Directive(d) => Dynamic::from(d.clone()),
    _ => return None,
  })
}

pub(super) fn type_signature(ty: &ExtendedType) -> String {
  let keyword = match ty {
    ExtendedType::Object(_) => "type",
    ExtendedType::InputObject(_) => "input",
    _ => type_kind(ty),
  };
  format!("{keyword} {}", ty.name())
}

pub(super) fn directive_signature(directive: &DirectiveDefinition) -> String {
  let args = arguments_signature(&directive.arguments);
  let repeatable = if directive.repeatable { " repeatable" } else { "" };
  let locations = directive
    .locations
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join(" | ");
  format!("directive @{}{args}{repeatable} on {locations}", directive.name)
}

pub(in crate::codemode::registrar) fn field_signature(field: &FieldDefinition) -> String {
  format!("{}{}: {}", field.name, arguments_signature(&field.arguments), field.ty)
}

fn arguments_signature(arguments: &[Node<InputValueDefinition>]) -> String {
  if arguments.is_empty() {
    return String::new();
  }
  let mut text = String::from("(");
  for (index, argument) in arguments.iter().enumerate() {
    if index > 0 {
      text.push_str(", ");
    }
    text.push_str(&input_signature(argument));
  }
  text.push(')');
  text
}

pub(in crate::codemode::registrar) fn input_signature(input: &InputValueDefinition) -> String {
  let mut text = format!("{}: {}", input.name, input.ty);
  if let Some(value) = &input.default_value {
    text.push_str(" = ");
    text.push_str(&value.serialize().no_indent().to_string());
  }
  text
}
