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

//! Schema-independent projection of a resolved field path, ready to return as JSON.

use rhai::{Dynamic, INT, Map};

pub(in crate::codemode::registrar) struct FieldPath {
  from: String,
  to: String,
  depth: usize,
  steps: Vec<PathStep>,
  required_arguments: Vec<RequiredArgument>,
}

pub(in crate::codemode::registrar) enum PathStep {
  Field {
    coordinate: String,
    name: String,
    signature: String,
    ty: String,
    named_type: String,
  },
  TypeCondition {
    type_condition: String,
  },
}

struct RequiredArgument {
  coordinate: String,
  ty: String,
}

impl FieldPath {
  pub(in crate::codemode::registrar) fn new(from: String) -> Self {
    Self {
      to: from.clone(),
      from,
      depth: 0,
      steps: Vec::new(),
      required_arguments: Vec::new(),
    }
  }

  pub(in crate::codemode::registrar) fn push_step(&mut self, step: PathStep) {
    match &step {
      PathStep::Field { named_type, .. } => {
        self.depth += 1;
        self.to.clone_from(named_type);
      }
      PathStep::TypeCondition { type_condition } => self.to.clone_from(type_condition),
    }
    self.steps.push(step);
  }

  pub(in crate::codemode::registrar) fn push_required_argument(&mut self, coordinate: String, ty: String) {
    self.required_arguments.push(RequiredArgument { coordinate, ty });
  }

  pub(in crate::codemode::registrar) fn into_map(self) -> Map {
    Map::from_iter([
      ("from".into(), self.from.into()),
      ("to".into(), self.to.into()),
      ("depth".into(), Dynamic::from_int(self.depth as INT)),
      (
        "steps".into(),
        Dynamic::from_iter(self.steps.into_iter().map(PathStep::into_dynamic)),
      ),
      (
        "required_arguments".into(),
        Dynamic::from_iter(self.required_arguments.into_iter().map(RequiredArgument::into_dynamic)),
      ),
    ])
  }
}

impl PathStep {
  fn into_dynamic(self) -> Dynamic {
    Dynamic::from_map(match self {
      Self::Field {
        coordinate,
        name,
        signature,
        ty,
        named_type,
      } => Map::from_iter([
        ("coordinate".into(), coordinate.into()),
        ("name".into(), name.into()),
        ("signature".into(), signature.into()),
        ("type".into(), ty.into()),
        ("named_type".into(), named_type.into()),
      ]),
      Self::TypeCondition { type_condition } => Map::from_iter([("type_condition".into(), type_condition.into())]),
    })
  }
}

impl RequiredArgument {
  fn into_dynamic(self) -> Dynamic {
    Dynamic::from_map(Map::from_iter([
      ("coordinate".into(), self.coordinate.into()),
      ("type".into(), self.ty.into()),
    ]))
  }
}
