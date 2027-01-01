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
use clap::{Args, Subcommand};
use mockql_core::codemode::Execution;

#[derive(Debug, Args)]
pub(super) struct CodeModeCommonArgs {
  #[command(flatten)]
  source: SchemaSource,

  /// Allow scripts to send mutations that can change live data.
  #[arg(long, requires = "graphql_url", conflicts_with = "schema")]
  allow_mutations: bool,
}

#[derive(Debug, Subcommand)]
enum CodeModeTransport {
  /// Serve MCP over stdio.
  Stdio(CodeModeCommonArgs),

  /// Serve MCP over stateless Streamable HTTP at `http://127.0.0.1:<port>/mcp`.
  Http {
    #[command(flatten)]
    common: CodeModeCommonArgs,

    /// Port to listen on. Use 0 to let the operating system pick a free port.
    #[arg(long, default_value_t = 8080)]
    port: u16,
  },
}

#[derive(Debug, Args)]
#[command(
  after_help = super::TOOL_GUIDE,
  subcommand_negates_reqs = true,
  args_conflicts_with_subcommands = true
)]
pub(crate) struct CodeModeArgs {
  #[command(subcommand)]
  transport: Option<CodeModeTransport>,

  #[command(flatten)]
  common: CodeModeCommonArgs,
}

impl CodeModeArgs {
  pub(super) fn into_parts(self) -> (CodeModeCommonArgs, Option<u16>) {
    match self.transport {
      Some(CodeModeTransport::Stdio(common)) => (common, None),
      Some(CodeModeTransport::Http { common, port }) => (common, Some(port)),
      None => (self.common, None),
    }
  }
}

impl CodeModeCommonArgs {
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
  use crate::Commands;
  use crate::MockQLCli;
  use clap::Parser;
  use clap::error::ErrorKind;

  fn parse(args: &[&str]) -> Option<u16> {
    let app = MockQLCli::try_parse_from(args).unwrap();
    let Commands::CodeMode(args) = app.command else {
      panic!("expected codemode command");
    };
    args.into_parts().1
  }

  #[test]
  fn help_lists_cli_options_without_the_rhai_reference() {
    let help = MockQLCli::try_parse_from(["mockql", "codemode", "--help"]).unwrap_err();
    assert_eq!(help.kind(), ErrorKind::DisplayHelp);
    let text = help.to_string();
    assert!(text.contains("mockql codemode"));
    assert!(text.contains("--graphql-url"));
    assert!(text.contains("reference({})"));
    assert!(text.contains("stdio"));
    assert!(text.contains("http"));
    assert!(!text.contains("Rhai API:"));
  }

  #[test]
  fn requires_a_schema_source() {
    for args in [
      vec!["mockql", "codemode"],
      vec!["mockql", "codemode", "stdio"],
      vec!["mockql", "codemode", "http"],
    ] {
      let missing = MockQLCli::try_parse_from(args).unwrap_err();
      assert_eq!(missing.kind(), ErrorKind::MissingRequiredArgument);
    }
    MockQLCli::try_parse_from(["mockql", "codemode", "--graphql-url", "https://example.com/graphql"]).unwrap();
  }

  #[test]
  fn parses_stdio_and_http_transports() {
    assert_eq!(parse(&["mockql", "codemode", "--schema", "schema.graphql"]), None);
    assert_eq!(
      parse(&["mockql", "codemode", "stdio", "--schema", "schema.graphql"]),
      None
    );
    assert_eq!(
      parse(&["mockql", "codemode", "http", "--schema", "schema.graphql"]),
      Some(8080)
    );
    assert_eq!(
      parse(&[
        "mockql",
        "codemode",
        "http",
        "--schema",
        "schema.graphql",
        "--port",
        "9000"
      ]),
      Some(9000)
    );
    assert_eq!(
      parse(&[
        "mockql",
        "codemode",
        "http",
        "--graphql-url",
        "https://example.com/graphql",
        "--header",
        "a:b",
        "--allow-mutations",
        "--port",
        "0",
      ]),
      Some(0)
    );
  }

  #[test]
  fn rejects_flags_before_the_transport_subcommand() {
    let err = MockQLCli::try_parse_from(["mockql", "codemode", "--schema", "schema.graphql", "http"]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
  }

  #[test]
  fn rejects_mutations_without_an_endpoint() {
    let err =
      MockQLCli::try_parse_from(["mockql", "codemode", "--schema", "schema.graphql", "--allow-mutations"]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::ArgumentConflict);
  }

  #[test]
  fn rejects_mutations_without_an_endpoint_on_subcommands() {
    for transport in ["stdio", "http"] {
      let err = MockQLCli::try_parse_from([
        "mockql",
        "codemode",
        transport,
        "--schema",
        "schema.graphql",
        "--allow-mutations",
      ])
      .unwrap_err();
      assert_eq!(err.kind(), ErrorKind::ArgumentConflict, "{transport}");
    }
  }

  #[test]
  fn rejects_port_without_http_transport() {
    for args in [
      vec![
        "mockql",
        "codemode",
        "stdio",
        "--schema",
        "schema.graphql",
        "--port",
        "9000",
      ],
      vec!["mockql", "codemode", "--schema", "schema.graphql", "--port", "9000"],
    ] {
      let err = MockQLCli::try_parse_from(args).unwrap_err();
      assert_eq!(err.kind(), ErrorKind::UnknownArgument);
    }
  }

  #[test]
  fn rejects_removed_mode_and_script_flags() {
    for flag in ["--mcp", "--code", "--script"] {
      let err = MockQLCli::try_parse_from(["mockql", "codemode", "--schema", "schema.graphql", flag]).unwrap_err();
      assert_eq!(err.kind(), ErrorKind::UnknownArgument, "{flag}");
    }
  }
}
