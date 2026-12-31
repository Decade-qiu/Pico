#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if pico_lib::maybe_run_script_worker() {
        return;
    }
    pico_lib::run()
}
