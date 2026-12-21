//! The speech worker as a program of its own, for this crate's tests.
fn main() {
    if !aai_voice::worker::run_if_asked() {
        eprintln!("started by tests with --voice-worker <task> <folder>");
        std::process::exit(2);
    }
}
