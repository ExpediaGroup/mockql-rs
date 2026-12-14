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

//! GraphQL.js executable AST (noLocation), separate from Apollo's validated, typed nodes.

use apollo_compiler::ast::{Argument, DirectiveList, Type, Value};
use apollo_compiler::executable::{Selection, SelectionSet};
use apollo_compiler::{ExecutableDocument, Name, Node};
use rhai::{Dynamic, Map};

pub(super) const KEYS: &[(&str, &[&str])] = &[
  ("Document", &["definitions"]),
  (
    "OperationDefinition",
    &["name", "variableDefinitions", "directives", "selectionSet"],
  ),
  (
    "FragmentDefinition",
    &["name", "typeCondition", "directives", "selectionSet"],
  ),
  (
    "VariableDefinition",
    &["variable", "type", "defaultValue", "directives"],
  ),
  ("SelectionSet", &["selections"]),
  ("Field", &["alias", "name", "arguments", "directives", "selectionSet"]),
  ("FragmentSpread", &["name", "directives"]),
  ("InlineFragment", &["typeCondition", "directives", "selectionSet"]),
  ("Argument", &["name", "value"]),
  ("Directive", &["name", "arguments"]),
  ("Variable", &["name"]),
  ("NamedType", &["name"]),
  ("ListType", &["type"]),
  ("NonNullType", &["type"]),
  ("ListValue", &["values"]),
  ("ObjectValue", &["fields"]),
  ("ObjectField", &["name", "value"]),
  ("Name", &[]),
  ("IntValue", &[]),
  ("FloatValue", &[]),
  ("StringValue", &[]),
  ("BooleanValue", &[]),
  ("NullValue", &[]),
  ("EnumValue", &[]),
];

fn node<const N: usize>(kind: &str, fields: [(&str, Dynamic); N]) -> Dynamic {
  let mut map = Map::new();
  map.insert("kind".into(), kind.into());
  for (key, value) in fields {
    if !value.is_unit() {
      map.insert(key.into(), value);
    }
  }
  Dynamic::from_map(map)
}

fn name(n: &Name) -> Dynamic {
  node("Name", [("value", n.as_str().into())])
}

fn variable(n: &Name) -> Dynamic {
  node("Variable", [("name", name(n))])
}

fn named_type(n: &Name) -> Dynamic {
  node("NamedType", [("name", name(n))])
}

fn ty(t: &Type) -> Dynamic {
  let inner = match t {
    Type::Named(n) | Type::NonNullNamed(n) => named_type(n),
    Type::List(inner) | Type::NonNullList(inner) => node("ListType", [("type", ty(inner))]),
  };
  if t.is_non_null() {
    node("NonNullType", [("type", inner)])
  } else {
    inner
  }
}

struct Ast<'a>(&'a ExecutableDocument);

impl Ast<'_> {
  fn value(&self, v: &Node<Value>) -> Dynamic {
    match v.as_ref() {
      Value::Variable(n) => variable(n),
      Value::Int(i) => node("IntValue", [("value", i.as_str().into())]),
      Value::Float(f) => node("FloatValue", [("value", f.as_str().into())]),
      Value::Boolean(b) => node("BooleanValue", [("value", (*b).into())]),
      Value::Null => node("NullValue", []),
      Value::Enum(n) => node("EnumValue", [("value", n.as_str().into())]),
      Value::String(s) => {
        let block = v
          .location()
          .is_some_and(|loc| self.0.sources[&loc.file_id()].source_text()[loc.offset()..].starts_with("\"\"\""));
        node("StringValue", [("value", s.as_str().into()), ("block", block.into())])
      }
      Value::List(items) => node(
        "ListValue",
        [("values", Dynamic::from_iter(items.iter().map(|v| self.value(v))))],
      ),
      Value::Object(fields) => {
        let fields = fields
          .iter()
          .map(|(n, v)| node("ObjectField", [("name", name(n)), ("value", self.value(v))]));
        node("ObjectValue", [("fields", Dynamic::from_iter(fields))])
      }
    }
  }

  fn arguments(&self, args: &[Node<Argument>]) -> Dynamic {
    Dynamic::from_iter(
      args
        .iter()
        .map(|a| node("Argument", [("name", name(&a.name)), ("value", self.value(&a.value))])),
    )
  }

  fn directives(&self, directives: &DirectiveList) -> Dynamic {
    Dynamic::from_iter(directives.iter().map(|d| {
      node(
        "Directive",
        [("name", name(&d.name)), ("arguments", self.arguments(&d.arguments))],
      )
    }))
  }

  fn selections(&self, set: &SelectionSet) -> Dynamic {
    if set.is_empty() {
      return Dynamic::UNIT;
    }
    let selections = set.selections.iter().map(|s| match s {
      Selection::Field(f) => node(
        "Field",
        [
          ("alias", f.alias.as_ref().map_or(Dynamic::UNIT, name)),
          ("name", name(&f.name)),
          ("arguments", self.arguments(&f.arguments)),
          ("directives", self.directives(&f.directives)),
          ("selectionSet", self.selections(&f.selection_set)),
        ],
      ),
      Selection::FragmentSpread(f) => node(
        "FragmentSpread",
        [
          ("name", name(&f.fragment_name)),
          ("directives", self.directives(&f.directives)),
        ],
      ),
      Selection::InlineFragment(f) => node(
        "InlineFragment",
        [
          (
            "typeCondition",
            f.type_condition.as_ref().map_or(Dynamic::UNIT, named_type),
          ),
          ("directives", self.directives(&f.directives)),
          ("selectionSet", self.selections(&f.selection_set)),
        ],
      ),
    });
    node("SelectionSet", [("selections", Dynamic::from_iter(selections))])
  }
}

pub(in super::super) fn document(doc: &ExecutableDocument) -> Dynamic {
  let ast = Ast(doc);
  let mut definitions = Vec::new();
  for op in doc.operations.iter() {
    let vars = op.variables.iter().map(|v| {
      node(
        "VariableDefinition",
        [
          ("variable", variable(&v.name)),
          ("type", ty(&v.ty)),
          (
            "defaultValue",
            v.default_value.as_ref().map_or(Dynamic::UNIT, |v| ast.value(v)),
          ),
          ("directives", ast.directives(&v.directives)),
        ],
      )
    });
    definitions.push((
      op.location(),
      node(
        "OperationDefinition",
        [
          ("operation", op.operation_type.to_string().into()),
          ("name", op.name.as_ref().map_or(Dynamic::UNIT, name)),
          ("variableDefinitions", Dynamic::from_iter(vars)),
          ("directives", ast.directives(&op.directives)),
          ("selectionSet", ast.selections(&op.selection_set)),
        ],
      ),
    ));
  }
  for f in doc.fragments.values() {
    definitions.push((
      f.location(),
      node(
        "FragmentDefinition",
        [
          ("name", name(&f.name)),
          ("typeCondition", named_type(f.type_condition())),
          ("directives", ast.directives(&f.directives)),
          ("selectionSet", ast.selections(&f.selection_set)),
        ],
      ),
    ));
  }
  // Apollo separates operations and fragments; visit the original definition order.
  definitions.sort_by_key(|(loc, _)| loc.map(|s| s.offset()));
  node(
    "Document",
    [(
      "definitions",
      Dynamic::from_iter(definitions.into_iter().map(|(_, d)| d)),
    )],
  )
}
