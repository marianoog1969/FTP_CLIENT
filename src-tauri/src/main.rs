#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().any(|a| a == cliente_ftp_lib::background::FLAG) {
        cliente_ftp_lib::background::run();
    } else {
        cliente_ftp_lib::run();
    }
}
