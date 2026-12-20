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

use super::super::get_fields::fields;
use super::super::get_type::lookup_type;
use super::super::options::{finish, take_limit};
use super::super::utilities::matches_pattern;
use super::super::{ImplementerIndex, ScriptResult};
use crate::codemode::registrar::types::TypeSummary;
use crate::codemode::registrar::types::schema::{field_signature, input_signature};
use apollo_compiler::Schema;
use apollo_compiler::ast::DirectiveList;
use apollo_compiler::schema::ExtendedType;
use rhai::Map;

const CALLER: &str = "describe_type";
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 50;

struct Options {
  pattern: String,
  limit: usize,
  include_deprecated: bool,
}

impl Options {
  fn parse(mut options: Map) -> ScriptResult<Self> {
    let limit = take_limit(&mut options, CALLER, DEFAULT_LIMIT, MAX_LIMIT)?;
    let pattern = match options.remove("pattern") {
      Some(value) => value
        .as_immutable_string_ref()
        .map_err(|_| format!("{CALLER}: pattern must be a string"))?
        .to_string(),
      None => String::new(),
    };
    let include_deprecated = match options.remove("include_deprecated") {
      Some(value) => value
        .as_bool()
        .map_err(|_| format!("{CALLER}: include_deprecated must be a boolean"))?,
      None => false,
    };
    finish(&options, CALLER)?;
    Ok(Self {
      pattern,
      limit,
      include_deprecated,
    })
  }

  fn matches(&self, name: &str, directives: &DirectiveList) -> bool {
    matches_pattern(name, &self.pattern) && (self.include_deprecated || !directives.has("deprecated"))
  }
}

struct Bounded {
  items: Vec<String>,
  total: usize,
  truncated: bool,
}

fn bound<T>(items: impl Iterator<Item = T>, limit: usize, render: impl Fn(T) -> String) -> Bounded {
  let mut rendered = Vec::with_capacity(limit);
  let mut total = 0;
  for item in items {
    if total < limit {
      rendered.push(render(item));
    }
    total += 1;
  }
  Bounded {
    items: rendered,
    total,
    truncated: total > limit,
  }
}

fn fields_and_interfaces<'a>(
  ty: &ExtendedType,
  interfaces: impl Iterator<Item = &'a str>,
  options: &Options,
) -> (Bounded, Bounded) {
  let field_list = bound(
    fields(ty)
      .into_iter()
      .flatten()
      .filter(|(_, field)| options.matches(field.node.name.as_str(), &field.node.directives)),
    options.limit,
    |(_, field)| field_signature(&field.node),
  );
  let interface_list = bound(interfaces, options.limit, str::to_owned);
  (field_list, interface_list)
}

pub(super) fn describe_type(
  schema: &Schema,
  implementers: &ImplementerIndex,
  name: &str,
  options: Map,
) -> ScriptResult<TypeSummary> {
  let options = Options::parse(options)?;
  let ty = lookup_type(schema, CALLER, name)?;
  Ok(match ty {
    ExtendedType::Scalar(_) => TypeSummary::Scalar {
      name: ty.name().to_string(),
    },
    ExtendedType::Object(t) => {
      let interfaces = t.implements_interfaces.iter().map(|name| name.as_str());
      let (field_list, interface_list) = fields_and_interfaces(ty, interfaces, &options);
      TypeSummary::Object {
        name: ty.name().to_string(),
        total: field_list.total,
        truncated: field_list.truncated || interface_list.truncated,
        fields: field_list.items,
        interfaces: interface_list.items,
      }
    }
    ExtendedType::Interface(t) => {
      let interfaces = t.implements_interfaces.iter().map(|name| name.as_str());
      let (field_list, interface_list) = fields_and_interfaces(ty, interfaces, &options);
      let possible_names = implementers
        .get_or_init(|| schema.implementers_map())
        .get(&t.name)
        .into_iter()
        .flat_map(|index| index.objects.iter().map(|name| name.as_str()));
      let possible = bound(possible_names, options.limit, str::to_owned);
      TypeSummary::Interface {
        name: ty.name().to_string(),
        total: field_list.total,
        truncated: field_list.truncated || interface_list.truncated || possible.truncated,
        fields: field_list.items,
        interfaces: interface_list.items,
        possible_types: possible.items,
      }
    }
    ExtendedType::Union(t) => {
      let possible = bound(t.members.iter().map(|name| name.as_str()), options.limit, str::to_owned);
      TypeSummary::Union {
        name: ty.name().to_string(),
        total: possible.total,
        truncated: possible.truncated,
        possible_types: possible.items,
      }
    }
    ExtendedType::InputObject(t) => {
      let matched = || {
        t.fields
          .values()
          .filter(|field| options.matches(field.node.name.as_str(), &field.node.directives))
      };
      let input_fields = bound(matched(), options.limit, |field| input_signature(&field.node));
      let required_fields = bound(
        matched().filter(|field| field.node.is_required()),
        options.limit,
        |field| input_signature(&field.node),
      );
      TypeSummary::InputObject {
        name: ty.name().to_string(),
        total: input_fields.total,
        truncated: input_fields.truncated || required_fields.truncated,
        input_fields: input_fields.items,
        required_fields: required_fields.items,
        is_one_of: t.directives.has("oneOf"),
      }
    }
    ExtendedType::Enum(t) => {
      let values = bound(
        t.values
          .values()
          .filter(|value| options.matches(value.node.value.as_str(), &value.node.directives)),
        options.limit,
        |value| value.node.value.to_string(),
      );
      TypeSummary::Enum {
        name: ty.name().to_string(),
        total: values.total,
        truncated: values.truncated,
        values: values.items,
      }
    }
  })
}
