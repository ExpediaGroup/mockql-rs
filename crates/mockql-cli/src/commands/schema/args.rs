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

use crate::commands::shared::SchemaSource;
use clap::Args;

#[derive(Debug, Clone, Args)]
pub(crate) struct SchemaArgs {
  /// Minify Schema SDL into a token-friendly representation.
  #[arg(long)]
  pub(super) minify: bool,
  #[command(flatten)]
  pub(in crate::commands) source: SchemaSource,
}
