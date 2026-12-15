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

use apollo_compiler::ast::{DirectiveList, InputValueDefinition, Type, Value};
use apollo_compiler::collections::HashSet;
use apollo_compiler::executable::{Operation, Selection};
use apollo_compiler::validation::{DiagnosticList, Valid};
use apollo_compiler::{ExecutableDocument, Node, Schema};

pub(in crate::codemode::registrar::functions) fn validate(
  schema: &Valid<Schema>,
  source: &str,
) -> Result<ExecutableDocument, Vec<String>> {
  checked_document(schema, source, |errors| {
    errors
      .iter()
      .map(|d| match d.line_column_range() {
        Some(span) => format!("{}:{} {}", span.start.line, span.start.column, d.error),
        None => d.error.to_string(),
      })
      .collect()
  })
}

pub(in crate::codemode::registrar::functions) fn checked_document(
  schema: &Valid<Schema>,
  source: &str,
  render: fn(&DiagnosticList) -> Vec<String>,
) -> Result<ExecutableDocument, Vec<String>> {
  // Validating Apollo's partial tree after a build error can misreport a missing parent selection.
  let doc = ExecutableDocument::parse(schema, source, "operation.graphql")
    .map_err(|mut err| {
      err.errors.merge(DiagnosticList::new(schema.sources.clone()));
      render(&err.errors)
    })?
    .validate(schema)
    .map_err(|err| render(&err.errors))?;
  // Apollo 1.32 misses duplicate input keys, nested variable wrappers and @oneOf.
  let mut messages = Vec::new();
  for op in doc.operations.iter() {
    check_inputs(schema, &doc, op, &mut messages);
  }
  if !messages.is_empty() {
    return Err(messages);
  }
  Ok(doc.into_inner())
}

fn check_inputs(schema: &Schema, doc: &ExecutableDocument, op: &Operation, messages: &mut Vec<String>) {
  let argument = |def: &InputValueDefinition, value: &Node<Value>, messages: &mut Vec<String>| {
    check_value(schema, doc, op, &def.ty, value, def.default_value.is_some(), messages);
  };
  let directives = |list: &DirectiveList, messages: &mut Vec<String>| {
    for d in list {
      for arg in &d.arguments {
        if let Some(def) = schema.directive_definitions[&d.name].argument_by_name(&arg.name) {
          argument(def, &arg.value, messages);
        }
      }
    }
  };
  directives(&op.directives, messages);
  for var in &op.variables {
    directives(&var.directives, messages);
    if let Some(value) = &var.default_value {
      check_value(schema, doc, op, &var.ty, value, false, messages);
    }
  }
  // A fragment can be shared by operations with different variable declarations.
  let mut seen = HashSet::default();
  let mut stack = vec![&op.selection_set];
  while let Some(set) = stack.pop() {
    for selection in &set.selections {
      directives(selection.directives(), messages);
      match selection {
        Selection::Field(field) => {
          for arg in &field.arguments {
            if let Some(def) = field.definition.argument_by_name(&arg.name) {
              argument(def, &arg.value, messages);
            }
          }
          if !field.selection_set.is_empty() {
            stack.push(&field.selection_set);
          }
        }
        Selection::InlineFragment(f) => stack.push(&f.selection_set),
        Selection::FragmentSpread(s) => {
          if seen.insert(&s.fragment_name) {
            let fragment = &doc.fragments[&s.fragment_name];
            directives(&fragment.directives, messages);
            stack.push(&fragment.selection_set);
          }
        }
      }
    }
  }
}

fn check_value(
  schema: &Schema,
  doc: &ExecutableDocument,
  op: &Operation,
  ty: &Type,
  value: &Node<Value>,
  has_default: bool,
  messages: &mut Vec<String>,
) {
  let located = |v: &Node<Value>, message: String| match v.line_column_range(&doc.sources) {
    Some(span) => format!("{}:{} {message}", span.start.line, span.start.column),
    None => message,
  };
  match value.as_ref() {
    Value::Variable(name) => {
      if let Some(var) = op.variables.iter().find(|v| v.name == *name) {
        let defaulted = has_default || var.default_value.as_ref().is_some_and(|v| !v.is_null());
        let compatible = var.ty.is_assignable_to(ty) || defaulted && var.ty.is_assignable_to(&ty.clone().nullable());
        if !compatible {
          messages.push(located(
            value,
            format!("Variable ${name}: {} cannot be used here; expected {ty}", var.ty),
          ));
        }
      }
    }
    Value::List(values) if ty.is_list() => {
      for v in values {
        check_value(schema, doc, op, ty.item_type(), v, false, messages);
      }
    }
    Value::Object(fields) => {
      let Some(input) = schema.get_input_object(ty.inner_named_type()) else {
        return;
      };
      if input.directives.has("oneOf") {
        if fields.len() != 1 || matches!(fields[0].1.as_ref(), Value::Null) {
          messages.push(located(
            value,
            format!("{} @oneOf requires exactly one non-null field", input.name),
          ));
        } else if let Value::Variable(name) = fields[0].1.as_ref()
          && let Some(var) = op.variables.iter().find(|v| v.name == *name)
          && !var.ty.is_non_null()
        {
          messages.push(located(
            &fields[0].1,
            format!(
              "{} @oneOf requires a non-null variable; declare ${name}: {}!",
              input.name, var.ty
            ),
          ));
        }
      }
      let mut seen = HashSet::default();
      for (name, v) in fields {
        if !seen.insert(name) {
          messages.push(located(
            v,
            format!("Duplicate input field `{}.{name}`; provide it only once", input.name),
          ));
        }
        if let Some(def) = input.fields.get(name) {
          check_value(schema, doc, op, &def.ty, v, def.default_value.is_some(), messages);
        }
      }
    }
    _ => (),
  }
}
