#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    // askpass mode: console.rs runs `ssh -W` with SSH_ASKPASS pointing at this binary
    if let Ok(pw) = std::env::var("APUAMA_ASKPASS") {
        let prompt = std::env::args().nth(1).unwrap_or_default();
        // never accept an unknown host key on the user's behalf
        println!("{}", if prompt.contains("(yes/no") { "no" } else { &pw });
        return;
    }
    apuama_lib::run()
}
