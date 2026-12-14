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

use apollo_compiler::Schema;
use apollo_compiler::schema::ExtendedType;
use rhai::Dynamic;

pub(super) fn get_interfaces(schema: &Schema, ty: &ExtendedType) -> Dynamic {
  let interfaces = match ty {
    ExtendedType::Object(t) => &t.implements_interfaces,
    ExtendedType::Interface(t) => &t.implements_interfaces,
    _ => return Dynamic::from_array(vec![]),
  };
  Dynamic::from_iter(interfaces.iter().map(|name| schema.types[name.as_str()].clone()))
}
