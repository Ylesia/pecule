#![forbid(unsafe_code)]

use clap::Parser;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    pecule::cli::run(pecule::cli::Cli::parse()).await
}
