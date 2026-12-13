//! Authoritative Cuprum CLI binary entrypoint.

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cuprum_cli::run_cli(&args, None).await {
        Ok(val) => {
            if let Some(help) = val.get("help").and_then(|v| v.as_str()) {
                println!("{help}");
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string())
                );
            }
        }
        Err(err) => {
            eprintln!("cuprum error: {err}");
            std::process::exit(1);
        }
    }
}
