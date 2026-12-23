//! The engine alone, for clients other than `lumora-play`, which starts its own.
//! See `lumora_engine::wire` for how to start it and talk to it.

fn main() -> std::process::ExitCode {
    lumora_engine::server::main()
}
