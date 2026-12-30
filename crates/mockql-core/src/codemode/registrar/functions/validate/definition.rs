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

use apollo_compiler::ast::{DirectiveList, InputValueDefinition, OperationType, Type, Value, VariableDefinition};
use apollo_compiler::collections::{HashMap, HashSet};
use apollo_compiler::executable::{Operation, Selection};
use apollo_compiler::validation::{DiagnosticList, Valid};
use apollo_compiler::{ExecutableDocument, Name, Node, Schema, name};

pub(in crate::codemode::registrar::functions) fn validate(
  schema: &Valid<Schema>,
  source: &str,
) -> Result<ExecutableDocument, Vec<String>> {
  checked_document(schema, source, compact)
}

fn compact(errors: &DiagnosticList) -> Vec<String> {
  errors
    .iter()
    .map(|d| {
      let mut message = d.error.to_string();
      // Apollo keeps the diagnostic kind private. Only the hint depends on its wording.
      if message.starts_with("operation must not select different types using the same name")
        || message.starts_with("operation must not provide conflicting field arguments for the same name")
        || message.starts_with("cannot select different fields into the same alias")
      {
        message.push_str(". Use distinct aliases to select both fields.");
      }
      match d.line_column_range() {
        Some(span) => format!("{}:{} {message}", span.start.line, span.start.column),
        None => message,
      }
    })
    .collect()
}

fn parse_document(
  schema: &Valid<Schema>,
  source: &str,
  render: fn(&DiagnosticList) -> Vec<String>,
) -> Result<ExecutableDocument, Vec<String>> {
  // Validating Apollo's partial tree after a build error can misreport a missing parent selection.
  ExecutableDocument::parse(schema, source, "operation.graphql").map_err(|mut err| {
    err.errors.merge(DiagnosticList::new(schema.sources.clone()));
    render(&err.errors)
  })
}

pub(in crate::codemode::registrar::functions) fn checked_document(
  schema: &Valid<Schema>,
  source: &str,
  render: fn(&DiagnosticList) -> Vec<String>,
) -> Result<ExecutableDocument, Vec<String>> {
  validate_parsed(schema, parse_document(schema, source, render)?, render)
}

fn validate_parsed(
  schema: &Valid<Schema>,
  doc: ExecutableDocument,
  render: fn(&DiagnosticList) -> Vec<String>,
) -> Result<ExecutableDocument, Vec<String>> {
  let doc = doc.validate(schema).map_err(|err| render(&err.errors))?;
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
    let has_default = def.default_value.is_some();
    check_value(schema, doc, op, Some(&def.ty), value, has_default, messages);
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
      check_value(schema, doc, op, Some(&var.ty), value, false, messages);
    }
  }
  // A fragment can be shared by operations with different variable declarations.
  let mut composites = Vec::new();
  let mut seen = HashSet::default();
  let mut stack = vec![&op.selection_set];
  while let Some(set) = stack.pop() {
    for selection in &set.selections {
      directives(selection.directives(), messages);
      match selection {
        Selection::Field(field) => {
          for arg in &field.arguments {
            if matches!(arg.value.as_ref(), Value::List(_) | Value::Object(_)) {
              composites.push((field, arg));
            }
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
  // Apollo 1.32 compares lists up to the shorter length in overlapping fields.
  if composites.len() > 1 {
    let mut slots = match merged_fields(schema, doc, &op.selection_set) {
      Ok(slots) => slots,
      Err(message) => {
        messages.push(message.into());
        return;
      }
    };
    let mut prior = HashMap::default();
    for (field, arg) in composites {
      if let Some(pos) = field.location()
        && let path = representative(&mut slots, pos.offset())
        && let Some(previous) = prior.insert((path, &arg.name), arg.value.as_ref())
        && !same_input(previous, &arg.value)
      {
        let error = format!(
          "Conflicting values of {}({}:). Use distinct aliases to select both fields.",
          field.response_key(),
          arg.name
        );
        messages.push(match arg.line_column_range(&doc.sources) {
          Some(span) => format!("{}:{} {error}", span.start.line, span.start.column),
          None => error,
        });
      }
    }
  }
}

fn same_input(left: &Value, right: &Value) -> bool {
  match (left, right) {
    (Value::List(a), Value::List(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_input(x, y)),
    (Value::Object(a), Value::Object(b)) => {
      a.len() == b.len()
        && a.iter().all(|(k, x)| {
          b.iter()
            .find(|(name, _)| name == k)
            .is_some_and(|(_, y)| same_input(x, y))
        })
    }
    _ => left == right,
  }
}

fn check_value(
  schema: &Schema,
  doc: &ExecutableDocument,
  op: &Operation,
  ty: Option<&Type>,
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
      let Some(var) = op.variables.iter().find(|v| v.name == *name) else {
        messages.push(located(value, format!("variable `${name}` is not defined")));
        return;
      };
      if let Some(ty) = ty {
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
    Value::List(values) => {
      // Within a scalar literal, a list's elements do not inherit the scalar's non-null wrapper.
      let scalar = ty.filter(|t| !t.is_list()).map(|t| t.clone().nullable());
      let item = scalar.as_ref().or_else(|| ty.map(Type::item_type));
      for v in values {
        check_value(schema, doc, op, item, v, false, messages);
      }
    }
    Value::Object(fields) => {
      // A custom scalar can contain objects. Their keys must still be unique and variables declared.
      let input = ty.and_then(|t| schema.get_input_object(t.inner_named_type()));
      if let Some(input) = input
        && input.directives.has("oneOf")
      {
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
          let owner = input.map(|i| format!("{}.", i.name)).unwrap_or_default();
          messages.push(located(
            v,
            format!("Duplicate input field `{owner}{name}`; provide it only once"),
          ));
        }
        let field = input.and_then(|i| i.fields.get(name));
        let has_default = field.is_some_and(|f| f.default_value.is_some());
        check_value(schema, doc, op, field.map(|f| f.ty.as_ref()), v, has_default, messages);
      }
    }
    _ => (),
  }
}

// A shared fragment can join groups that were seen under separate parent fields.
fn representative(slots: &mut HashMap<usize, usize>, mut id: usize) -> usize {
  while let Some(&parent) = slots.get(&id)
    && parent != id
  {
    let next = slots[&parent];
    slots.insert(id, next);
    id = next;
  }
  id
}

// Repeated selections of one response key must agree on their arguments, including across fragments.
// Descend once per set of overlapping selections, even when fragments share several parents.
fn merged_fields(
  schema: &Schema,
  doc: &ExecutableDocument,
  root: &apollo_compiler::executable::SelectionSet,
) -> Result<HashMap<usize, usize>, &'static str> {
  const TOO_COMPLEX: &str = "too many overlapping selections; use fewer fragment spreads or aliases";
  let mut visited = HashSet::default();
  let mut slots = HashMap::default();
  let mut pending = vec![vec![root]];
  let mut standalone = HashSet::default();
  // Scalar selections with no arguments cannot share a draft variable or a conflicting input.
  let leaf = |selection: &Selection| {
    matches!(selection, Selection::Field(f)
      if f.definition.arguments.is_empty() && f.selection_set.is_empty())
  };
  let leaves: HashSet<_> = doc
    .fragments
    .iter()
    .filter_map(|(name, frag)| frag.selection_set.selections.iter().all(leaf).then_some(name))
    .collect();
  let mut budget = crate::codemode::MAX_RESPONSE_BYTES;
  while let Some(mut sets) = pending.pop() {
    // The same isolated fragment has the same internal merges under every alias.
    if let [set] = sets.as_slice()
      && let [Selection::FragmentSpread(f)] = set.selections.as_slice()
      && !standalone.insert(&f.fragment_name)
    {
      continue;
    }
    let mut seen = HashSet::default();
    let mut by_key = HashMap::<_, Vec<_>>::default();
    while let Some(set) = sets.pop() {
      for s in &set.selections {
        budget = budget.checked_sub(1).ok_or(TOO_COMPLEX)?;
        match s {
          Selection::Field(_) if leaf(s) => continue,
          Selection::Field(f) => by_key.entry(f.response_key()).or_default().push((&set.ty, f)),
          Selection::InlineFragment(f) => sets.push(&f.selection_set),
          Selection::FragmentSpread(spread) => {
            if !leaves.contains(&spread.fragment_name)
              && seen.insert(&spread.fragment_name)
              && let Some(f) = spread.fragment_def(doc)
            {
              sets.push(&f.selection_set);
            }
          }
        }
      }
    }
    for fields in by_key.into_values() {
      // An abstract parent overlaps each implementation. The implementations can still have independent children.
      let mut shared = Vec::new();
      let mut branches = HashMap::<_, Vec<_>>::default();
      for (ty, field) in fields {
        if schema.types[ty].is_object() {
          branches.entry(Some(ty)).or_default().push(field);
        } else {
          shared.push(field);
        }
      }
      if branches.is_empty() {
        branches.insert(None, Vec::new());
      }
      for group in branches.into_values() {
        budget = budget.checked_sub(shared.len()).ok_or(TOO_COMPLEX)?;
        let mut first = None;
        let mut children = Vec::new();
        let mut positions = Vec::new();
        for f in group.iter().chain(&shared) {
          let Some(pos) = f.location().map(|l| l.offset()) else {
            continue;
          };
          if group.len() + shared.len() > 1 {
            let root = representative(&mut slots, pos);
            let id = *first.get_or_insert(root);
            slots.insert(root, id);
          }
          if !f.selection_set.is_empty() {
            children.push(&f.selection_set);
            positions.push(pos);
          }
        }
        positions.sort_unstable();
        if !children.is_empty() && visited.insert(positions) {
          pending.push(children);
        }
      }
    }
  }
  Ok(slots)
}

pub(in super::super) fn draft_query(schema: &Valid<Schema>, source: &str, max_bytes: usize) -> Result<String, String> {
  const ONE_QUERY: &str = "expected a single query operation";
  const TOO_LARGE: &str = "query exceeds the response limit";
  let mut doc = parse_document(schema, source, compact).map_err(|e| e.join("\n"))?;
  // Reserve even undeclared variables so a new argument cannot accidentally bind one.
  let original = doc.serialize().no_indent().to_string();
  let op = doc.operations.get(None).map_err(|_| ONE_QUERY)?;
  if op.operation_type != OperationType::Query {
    return Err(ONE_QUERY.into());
  }
  let mut reserved = HashSet::default();
  let mut suffix = 1;
  let mut remaining = max_bytes.checked_sub(original.len()).ok_or(TOO_LARGE)?;
  let mut slots = merged_fields(schema, &doc, &op.selection_set)?;
  // A caller-supplied argument on a repeated field takes precedence in either order.
  let mut arguments = HashMap::default();
  let mut definitions = HashMap::<_, Vec<_>>::default();
  for field in op.all_fields(&doc) {
    if let Some(pos) = field.location()
      && slots.contains_key(&pos.offset())
    {
      let path = representative(&mut slots, pos.offset());
      let defs = definitions.entry(path).or_default();
      if !defs.iter().any(|def| field.definition.ptr_eq(def)) {
        defs.push(field.definition.clone());
      }
      for arg in &field.arguments {
        arguments.insert((path, arg.name.clone()), arg.clone());
      }
    }
  }
  let op = doc.operations.get_mut(None).map_err(|_| ONE_QUERY)?;
  // Visit each definition once, without expanding cyclic or repeated fragment spreads.
  let mut pending = Vec::new();
  for fragment in doc.fragments.values_mut().rev() {
    pending.extend(fragment.make_mut().selection_set.selections.iter_mut().rev());
  }
  pending.extend(op.selection_set.selections.iter_mut().rev());
  while let Some(selection) = pending.pop() {
    let children = match selection {
      Selection::FragmentSpread(_) => continue,
      Selection::InlineFragment(f) => &mut f.make_mut().selection_set,
      Selection::Field(f) => {
        // Only __typename placeholders added below have no source location.
        let Some(position) = f.location().map(|span| span.offset()) else {
          continue;
        };
        let path = representative(&mut slots, position);
        let field = f.make_mut();
        // Schema argument names are unique. Only arguments in the original query can collide.
        let supplied = field.arguments.len();
        for arg in &field.definition.arguments {
          if field.arguments[..supplied].iter().any(|a| a.name == arg.name) {
            continue;
          }
          let key = (path, arg.name.clone());
          if let Some(existing) = arguments.get(&key) {
            let size = existing.value.serialize().no_indent().to_string().len() + arg.name.len();
            remaining = remaining.checked_sub(size).ok_or(TOO_LARGE)?;
            field.arguments.push(existing.clone());
            continue;
          }
          // A non-null argument can have a default on only one side of an interface.
          let required = arg.is_required()
            || arg.ty.is_non_null()
              && definitions.get(&path).is_some_and(|defs| {
                defs.iter().any(|other| {
                  !other.ptr_eq(&field.definition) && other.argument_by_name(&arg.name).is_some_and(|a| a.is_required())
                })
              });
          if !required {
            continue;
          }
          let mut variable = arg.name.clone();
          while !reserved.insert(variable.clone()) || original.contains(&format!("${variable}")) {
            suffix += 1;
            variable = Name::new_unchecked(&format!("{}_{suffix}", arg.name));
          }
          // Bound expansion before serializing repeated fields with many required arguments.
          let minimum = variable.len() * 2 + arg.name.len() + arg.ty.to_string().len();
          remaining = remaining.checked_sub(minimum).ok_or(TOO_LARGE)?;
          let assigned = arguments
            .entry(key)
            .or_insert_with(|| (arg.name.clone(), Value::Variable(variable.clone())).into());
          field.arguments.push(assigned.clone());
          op.variables.push(Node::new(VariableDefinition {
            name: variable,
            ty: arg.ty.clone(),
            default_value: None,
            directives: Default::default(),
          }));
        }
        let set = &mut field.selection_set;
        if set.is_empty()
          && let Ok(typename) = set.new_field(schema, name!("__typename"))
        {
          set.push(typename);
        }
        set
      }
    };
    pending.extend(children.selections.iter_mut().rev());
  }
  let draft = doc.serialize().no_indent().to_string();
  if draft.len() > max_bytes {
    return Err(TOO_LARGE.into());
  }
  if let Err(errors) = validate(schema, &draft) {
    // Use the original locations for errors that survive reprinting.
    let messages = validate_parsed(schema, doc, compact).err().unwrap_or(errors);
    return Err(messages.join("\n"));
  }
  Ok(draft)
}
