//! Single-binary `codecard` CLI and stdio MCP Server entrypoint.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
  name = "codecard",
  version,
  about = "Pure-Rust declarative code card and code animation engine"
)]
struct Cli {
  #[command(subcommand)]
  command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
  /// Prints engine version, supported IR version, and bundled syntax coverage.
  Info {
    /// Output machine-readable JSON instead of plain text.
    #[arg(long)]
    json: bool,
  },
}

fn run(cli: Cli) -> Result<String, String> {
  match cli.command {
    Command::Info { json } => {
      if json {
        serde_json::to_string_pretty(&codecard_core::engine_capabilities())
          .map_err(|err| format!("failed to serialize info JSON: {err}"))
      } else {
        Ok(codecard_core::engine_banner())
      }
    }
  }
}

fn main() -> ExitCode {
  let cli = Cli::parse();
  match run(cli) {
    Ok(output) => {
      println!("{output}");
      ExitCode::SUCCESS
    }
    Err(err) => {
      eprintln!("error: {err}");
      ExitCode::FAILURE
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn info_command_emits_banner_and_valid_json() {
    let text_cli = Cli::try_parse_from(["codecard", "info"]).expect("parse info");
    let text_out = run(text_cli).expect("run info");
    assert!(text_out.contains("codecard-core"));

    let json_cli = Cli::try_parse_from(["codecard", "info", "--json"]).expect("parse info --json");
    let json_out = run(json_cli).expect("run info --json");
    let parsed: serde_json::Value = serde_json::from_str(&json_out).expect("valid json");
    assert_eq!(parsed["ir_version"], "0.1");
    assert!(parsed["syntax_count"].as_u64().unwrap_or(0) >= 150);
  }
}
