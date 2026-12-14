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

use apollo_compiler::schema::ExtendedType;
use rhai::Dynamic;

pub(super) fn get_input_fields(ty: &ExtendedType) -> Dynamic {
  Dynamic::from_iter(
    ty.as_input_object()
      .into_iter()
      .flat_map(|t| t.fields.values())
      .map(|f| f.node.clone()),
  )
}
