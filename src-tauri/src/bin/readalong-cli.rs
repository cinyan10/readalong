fn main() {
    if let Err(error) = readalong_lib::run_cli(std::env::args().skip(1).collect()) {
        eprintln!("{}", serde_json::json!({"error": error}));
        std::process::exit(1);
    }
}
