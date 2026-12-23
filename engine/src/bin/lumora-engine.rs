//! The engine alone, for clients other than `lumora-play`, which starts its own.
//! See `lumora_engine::wire` for how to start it and talk to it.

fn main() -> std::process::ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some(lumora_engine::guard::WORKER) => lumora_engine::server::main(),
        _ => lumora_engine::guard::main(),
    }
}
