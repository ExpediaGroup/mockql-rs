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
use mockql_core::codemode;

#[derive(Debug, Args)]
#[command(after_long_help = codemode::reference())]
pub(crate) struct CodeModeArgs {
  #[command(flatten)]
  pub(super) source: SchemaSource,
}

#[cfg(test)]
mod tests {
  use crate::MockQLCli;
  use clap::Parser;
  use clap::error::ErrorKind;

  #[test]
  fn help_exposes_the_api_without_a_schema() {
    let help = MockQLCli::try_parse_from(["mockql", "codemode", "--help"]).unwrap_err();
    assert_eq!(help.kind(), ErrorKind::DisplayHelp);
    assert!(help.to_string().contains("mockql codemode"));
    assert!(help.to_string().contains("get_root_fields_by_pattern(pattern)"));
    assert!(help.to_string().contains("return_named_type: String"));
  }

  #[test]
  fn requires_a_schema_source() {
    let missing = MockQLCli::try_parse_from(["mockql", "codemode"]).unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::MissingRequiredArgument);
    MockQLCli::try_parse_from(["mockql", "codemode", "--graphql-url", "https://example.com/graphql"]).unwrap();
  }

  #[test]
  fn rejects_removed_mode_and_script_flags() {
    for flag in ["--mcp", "--code", "--script"] {
      let err = MockQLCli::try_parse_from(["mockql", "codemode", "--schema", "schema.graphql", flag]).unwrap_err();
      assert_eq!(err.kind(), ErrorKind::UnknownArgument, "{flag}");
    }
  }
}
