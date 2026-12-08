//! `noevia-model add <ref>`: see `noevia_model_manager::add`. Talks to the model management
//! service at `MODEL_LOADER_URL` (default `http://127.0.0.1:8090`) with `MODEL_LOADER_TOKEN`.
use noevia_model_manager::add;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match add::parse(&args) {
        Ok(args) => args,
        Err(usage) => {
            eprintln!("{usage}");
            return std::process::ExitCode::from(64);
        }
    };
    let set = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let base = set("MODEL_LOADER_URL").unwrap_or_else(|| "http://127.0.0.1:8090".into());
    let token = set("MODEL_LOADER_TOKEN").unwrap_or_default();
    let run = async {
        let service = add::Service::new(&base, &token)?;
        add::add(&service, &args, |line| println!("{line}")).await
    };
    match run.await {
        Ok(code) => std::process::ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(message) => {
            println!(
                "{}",
                serde_json::json!({"step": "error", "error": message, "promoted": false})
            );
            std::process::ExitCode::FAILURE
        }
    }
}
