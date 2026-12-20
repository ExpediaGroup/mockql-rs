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

//! Collect one entry per searchable GraphQL coordinate, without copying schema definitions.

use super::super::get_fields::fields;
use crate::codemode::registrar::SEARCH_KINDS;
use crate::codemode::registrar::types::type_kind;
use crate::schema::is_injected_directive;
use apollo_compiler::ast::InputValueDefinition;
use apollo_compiler::schema::ExtendedType;
use apollo_compiler::{Node, Schema};

#[derive(Clone)]
pub(super) struct Candidate {
  pub coordinate: String,
  pub kind: &'static str,
}

pub(super) struct Entry<'a> {
  pub candidate: Candidate,
  pub owner: Option<&'a str>,
  pub name: &'a str,
  pub description: Option<&'a Node<str>>,
  pub related_names: Vec<&'a str>,
}

impl<'a> Entry<'a> {
  fn new(kind: &'static str, coordinate: String, name: &'a str, description: Option<&'a Node<str>>) -> Self {
    debug_assert!(
      SEARCH_KINDS.contains(&kind),
      "unknown search kind `{kind}` for {coordinate}"
    );
    Self {
      candidate: Candidate { coordinate, kind },
      owner: None,
      name,
      description,
      related_names: Vec::new(),
    }
  }

  fn add_arguments(&mut self, args: &'a [Node<InputValueDefinition>], kind: &'static str, entries: &mut Vec<Self>) {
    for arg in args {
      self.related_names.push(&arg.name);
      let coordinate = format!("{}({}:)", self.candidate.coordinate, arg.name);
      let mut entry = Self::new(kind, coordinate, &arg.name, arg.description.as_ref());
      entry.related_names.push(arg.ty.inner_named_type());
      entries.push(entry);
    }
  }
}

pub(super) fn collect(schema: &Schema) -> Vec<Entry<'_>> {
  let mut entries = Vec::new();
  for (name, ty) in &schema.types {
    if name.starts_with("__") {
      continue;
    }
    let mut parent = Entry::new(type_kind(ty), name.to_string(), name, ty.description());
    for (key, field) in fields(ty).into_iter().flatten() {
      parent.related_names.push(key);
      parent
        .related_names
        .extend(field.arguments.iter().map(|a| a.name.as_str()));
      let mut entry = Entry::new("field", format!("{name}.{key}"), key, field.description.as_ref());
      entry.owner = Some(name.as_str());
      entry.related_names.push(field.ty.inner_named_type());
      entry.add_arguments(&field.arguments, "argument", &mut entries);
      entries.push(entry);
    }
    match ty {
      ExtendedType::InputObject(input) => {
        for (key, field) in &input.fields {
          parent.related_names.push(key);
          let mut entry = Entry::new("input_field", format!("{name}.{key}"), key, field.description.as_ref());
          entry.related_names.push(field.ty.inner_named_type());
          entries.push(entry);
        }
      }
      ExtendedType::Enum(enumeration) => {
        for (key, value) in &enumeration.values {
          parent.related_names.push(key);
          entries.push(Entry::new(
            "enum_value",
            format!("{name}.{key}"),
            key,
            value.description.as_ref(),
          ));
        }
      }
      ExtendedType::Union(union) => parent.related_names.extend(union.members.iter().map(|m| m.as_str())),
      _ => (),
    }
    entries.push(parent);
  }
  for (name, directive) in &schema.directive_definitions {
    if name.starts_with("__") || is_injected_directive(directive) {
      continue;
    }
    let mut entry = Entry::new("directive", format!("@{name}"), name, directive.description.as_ref());
    entry.add_arguments(&directive.arguments, "directive_argument", &mut entries);
    entries.push(entry);
  }
  entries
}
