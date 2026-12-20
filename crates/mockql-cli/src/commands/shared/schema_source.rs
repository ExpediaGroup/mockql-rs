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

//! Schema inputs shared by `schema` and `codemode`.

use super::parse_header;
use crate::CliError;
use apollo_compiler::Schema;
use apollo_compiler::validation::Valid;
use clap::Args;
use mockql_core::{Header, SchemaLoadError, load_schema_from_file, load_schema_from_url};
use reqwest::Client;
use reqwest::Url;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Args)]
pub(crate) struct SchemaSource {
  /// Path to GraphQL schema file.
  #[arg(long, required_unless_present = "graphql_url", conflicts_with = "graphql_url")]
  schema: Option<PathBuf>,

  /// GraphQL server URL for introspection and, in Code Mode, live queries.
  #[arg(long, required_unless_present = "schema", value_parser = clap::value_parser!(Url))]
  graphql_url: Option<Url>,

  /// Headers sent with each GraphQL request. Repeat `--header name:value` for multiple headers.
  #[arg(long = "header", value_parser = parse_header, requires = "graphql_url", conflicts_with = "schema")]
  headers: Vec<Header>,

  /// HTTP request timeout, e.g. `30s` or `2m`.
  #[arg(long, default_value = "1m", value_parser = humantime::parse_duration)]
  timeout: Duration,
}

pub(in crate::commands) struct Endpoint {
  pub(in crate::commands) client: Client,
  pub(in crate::commands) url: Url,
  pub(in crate::commands) headers: Vec<Header>,
}

impl SchemaSource {
  /// True when schema and live operations come from `--graphql-url`.
  pub(in crate::commands) fn is_live(&self) -> bool {
    self.graphql_url.is_some()
  }

  pub(in crate::commands) async fn load(&self) -> Result<(Valid<Schema>, Option<Endpoint>), CliError> {
    if let Some(path) = &self.schema {
      return Ok((load_schema_from_file(path)?, None));
    }
    let url = self.graphql_url.clone().ok_or(SchemaLoadError::MissingGraphQLUrl)?;
    let client = Client::builder()
      .timeout(self.timeout)
      .build()
      .map_err(|e| CliError::ClientInit(e.to_string()))?;
    let schema = load_schema_from_url(&url, &self.headers, &client).await?;
    Ok((
      schema,
      Some(Endpoint {
        client,
        url,
        headers: self.headers.clone(),
      }),
    ))
  }
}

#[cfg(test)]
mod tests {
  use crate::Commands;
  use crate::MockQLCli;
  use clap::Parser;
  use clap::error::ErrorKind;
  use reqwest::header::HeaderName;
  use reqwest::header::HeaderValue;
  use std::path::PathBuf;
  use std::time::Duration;

  #[test]
  fn schema_requires_schema_or_graphql_url() {
    let result = MockQLCli::try_parse_from(["mockql", "schema"]);
    assert_eq!(result.unwrap_err().kind(), ErrorKind::MissingRequiredArgument);
  }

  #[test]
  fn schema_rejects_schema_and_graphql_url_together() {
    let result = MockQLCli::try_parse_from([
      "mockql",
      "schema",
      "--schema",
      "schema.graphql",
      "--graphql-url",
      "https://example.com/graphql",
    ]);
    assert_eq!(result.unwrap_err().kind(), ErrorKind::ArgumentConflict);
  }

  #[test]
  fn schema_rejects_an_invalid_graphql_url() {
    let result = MockQLCli::try_parse_from(["mockql", "schema", "--graphql-url", "not-a-url"]);
    assert_eq!(result.unwrap_err().kind(), ErrorKind::ValueValidation);
  }

  #[test]
  fn schema_rejects_header_with_local_schema() {
    let result = MockQLCli::try_parse_from([
      "mockql",
      "schema",
      "--schema",
      "schema.graphql",
      "--header",
      "client-info:test",
    ]);
    assert_eq!(result.unwrap_err().kind(), ErrorKind::ArgumentConflict);
  }

  #[test]
  fn schema_parses_local_schema_with_default_timeout() {
    let app = MockQLCli::try_parse_from(["mockql", "schema", "--schema", "schema.graphql"]).unwrap();

    let Commands::Schema(args) = app.command else {
      panic!("expected to parse schema command");
    };
    let args = args.source;
    assert_eq!(args.schema, Some(PathBuf::from("schema.graphql")));
    assert!(args.graphql_url.is_none());
    assert!(args.headers.is_empty());
    assert_eq!(args.timeout, Duration::from_secs(60));
  }

  #[test]
  fn schema_parses_graphql_url_headers_and_timeout() {
    let app = MockQLCli::try_parse_from([
      "mockql",
      "schema",
      "--graphql-url",
      "https://example.com/graphql",
      "--header",
      "client-info:test",
      "--timeout",
      "30s",
    ])
    .unwrap();

    let Commands::Schema(args) = app.command else {
      panic!("expected to parse schema command");
    };
    let args = args.source;
    assert!(args.schema.is_none());
    assert_eq!(args.graphql_url.unwrap().as_str(), "https://example.com/graphql");
    assert_eq!(args.headers.len(), 1);
    assert_eq!(args.headers[0].0, HeaderName::from_static("client-info"));
    assert_eq!(args.headers[0].1, HeaderValue::from_static("test"));
    assert_eq!(args.timeout, Duration::from_secs(30));
  }
}
