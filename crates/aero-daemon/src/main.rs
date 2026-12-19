//! `aero-daemon` binary entry point: parse CLI args and start a transport.

use std::path::PathBuf;

use aero_core::APP_VERSION;
use aero_daemon::{run_stdio, run_tcp};
use aero_service::default_data_dir;

fn print_help() {
    println!(
        "aero-daemon {APP_VERSION}\n\n\
         Usage: aero-daemon [OPTIONS]\n\n\
         Options:\n\
           --data-dir <dir>      Data directory (default: aero_service::default_data_dir())\n\
           --transport <mode>    stdio | tcp (default: stdio)\n\
           --port <u16>          TCP listen port, 0 = OS-assigned (default: 0; tcp only)\n\
           --log-level <level>   trace | debug | info | warn | error (default: info)\n\
           -h, --help            Show this help\n\
           -V, --version         Show version"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let mut data_dir = default_data_dir();
    let mut transport = String::from("stdio");
    let mut port: u16 = 0;
    let mut log_level: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--data-dir" => {
                i += 1;
                if i < args.len() {
                    data_dir = PathBuf::from(&args[i]);
                }
            }
            "--transport" => {
                i += 1;
                if i < args.len() {
                    transport = args[i].clone();
                }
            }
            "--port" => {
                i += 1;
                if i < args.len() {
                    port = args[i].parse().unwrap_or(0);
                }
            }
            "--log-level" => {
                i += 1;
                if i < args.len() {
                    log_level = Some(args[i].clone());
                }
            }
            "-h" | "--help" => {
                print_help();
                return;
            }
            "-V" | "--version" => {
                println!("aero-daemon {APP_VERSION}");
                return;
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let result = match transport.as_str() {
        "stdio" => run_stdio(&data_dir, log_level.as_deref()),
        "tcp" => run_tcp(&data_dir, port, log_level.as_deref()),
        other => {
            eprintln!("unknown transport: {other}");
            std::process::exit(2);
        }
    };

    if let Err(e) = result {
        eprintln!("[aero-daemon] fatal: {e}");
        std::process::exit(1);
    }
}
