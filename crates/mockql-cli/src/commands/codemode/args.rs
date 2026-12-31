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

use super::upstream;
use crate::CliError;
use crate::commands::shared::SchemaSource;
use apollo_compiler::{Schema, validation::Valid};
use clap::Args;
use mockql_core::codemode::Execution;

#[derive(Debug, Args)]
#[command(after_help = super::TOOL_GUIDE)]
pub(crate) struct CodeModeArgs {
  #[command(flatten)]
  source: SchemaSource,

  /// Allow scripts to send mutations that can change live data.
  #[arg(long, requires = "graphql_url", conflicts_with = "schema")]
  allow_mutations: bool,
}

impl CodeModeArgs {
  /// Whether live queries and mutations are enabled, known without loading the schema.
  pub(super) fn execution_flags(&self) -> (bool, bool) {
    (self.source.is_live(), self.allow_mutations)
  }

  pub(super) async fn load(&self) -> Result<(Valid<Schema>, Execution), CliError> {
    let (schema, endpoint) = self.source.load().await?;
    let execution = match endpoint {
      None => Execution::Offline,
      Some(endpoint) if self.allow_mutations => Execution::QueriesAndMutations(upstream::executor(endpoint)),
      Some(endpoint) => Execution::Queries(upstream::executor(endpoint)),
    };
    Ok((schema, execution))
  }
}

#[cfg(test)]
mod tests {
  use crate::MockQLCli;
  use clap::Parser;
  use clap::error::ErrorKind;

  #[test]
  fn help_lists_cli_options_without_the_rhai_reference() {
    let help = MockQLCli::try_parse_from(["mockql", "codemode", "--help"]).unwrap_err();
    assert_eq!(help.kind(), ErrorKind::DisplayHelp);
    let text = help.to_string();
    assert!(text.contains("mockql codemode"));
    assert!(text.contains("--graphql-url"));
    assert!(text.contains("reference({})"));
    assert!(!text.contains("Rhai API:"));
  }

  #[test]
  fn requires_a_schema_source() {
    let missing = MockQLCli::try_parse_from(["mockql", "codemode"]).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::MissingRequiredArgument);
    MockQLCli::try_parse_from(["mockql", "codemode", "--graphql-url", "https://example.com/graphql"]).unwrap();
  }

  #[test]
  fn rejects_mutations_without_an_endpoint() {
    let err =
      MockQLCli::try_parse_from(["mockql", "codemode", "--schema", "schema.graphql", "--allow-mutations"]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
  }

  #[test]
  fn rejects_removed_mode_and_script_flags() {
    for flag in ["--mcp", "--code", "--script"] {
      let err = MockQLCli::try_parse_from(["mockql", "codemode", "--schema", "schema.graphql", flag]).unwrap_err();
      assert_eq!(err.kind(), ErrorKind::UnknownArgument, "{flag}");
    }
  }
}
