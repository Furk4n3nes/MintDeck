#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(err) = mintdeck_lib::run() {
        eprintln!("MintDeck fatal startup error: {err}");
        std::process::exit(1);
    }
}
