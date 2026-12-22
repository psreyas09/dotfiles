mod daemon;
mod system;
mod ui;

use std::io::Write;
use std::os::unix::net::UnixStream;

fn send_command(cmd: &str) -> bool {
    let sock = daemon::socket_path();
    let Ok(mut stream) = UnixStream::connect(&sock) else {
        return false;
    };
    stream
        .write_all(format!("{}\n", cmd).as_bytes())
        .is_ok()
}

fn print_usage() {
    eprintln!(
        "Usage: waybar-island [OPTION]\n\
         \n\
         Options:\n\
         \t--daemon             Run background GTK4 layer-shell popup daemon\n\
         \t--toggle-clock       Toggle the Clock & Control Center popup\n\
         \t--toggle-battery     Toggle the Battery & Performance popup\n\
         \t--osd <kind> <val> [label]  Show Dynamic Island OSD alert\n\
         \t--close              Close any open popup\n\
         \t--quit               Stop the running daemon\n\
         \t--battery-svg        Write battery progress ring SVG and print its path\n\
         \t--stream-workspace   Stream active Niri workspace index JSON for Waybar\n\
         \t--help               Show this help message"
    );
}

fn main() {
    // Force GTK4's Cairo software renderer to skip OpenGL/Vulkan GPU context init
    // and keep RSS memory minimal (~30-35 MB).
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }

    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--daemon") | None => daemon::run(),
        Some("--toggle-clock") => {
            if !send_command("toggle-clock") {
                eprintln!("waybar-island daemon is not running");
                std::process::exit(1);
            }
        }
        Some("--toggle-battery") => {
            if !send_command("toggle-battery") {
                eprintln!("waybar-island daemon is not running");
                std::process::exit(1);
            }
        }
        Some("--toggle-media") => {
            if !send_command("toggle-media") {
                eprintln!("waybar-island daemon is not running");
                std::process::exit(1);
            }
        }
        Some("--toggle-wifi") => {
            if !send_command("toggle-wifi") {
                eprintln!("waybar-island daemon is not running");
                std::process::exit(1);
            }
        }
        Some("--toggle-bt") => {
            if !send_command("toggle-bt") {
                eprintln!("waybar-island daemon is not running");
                std::process::exit(1);
            }
        }
        Some("--toggle-power") => {
            if !send_command("toggle-power") {
                eprintln!("waybar-island daemon is not running");
                std::process::exit(1);
            }
        }
        Some("--osd") => {
            let mut args = std::env::args().skip(2);
            let kind = args.next().unwrap_or_else(|| "info".to_string());
            let val = args.next().unwrap_or_else(|| "0".to_string());
            let label = args.collect::<Vec<_>>().join(" ");
            let cmd = if label.is_empty() {
                format!("osd {} {}", kind, val)
            } else {
                format!("osd {} {} {}", kind, val, label)
            };
            if !send_command(&cmd) {
                std::process::exit(1);
            }
        }
        Some("--close") => {
            let _ = send_command("close");
        }
        Some("--quit") => {
            let _ = send_command("quit");
        }
        Some("--battery-svg") => {
            let path = system::write_battery_ring_svg();
            println!("{}", path.display());
        }
        Some("--stream-workspace") => system::stream_workspace_index(),
        Some("--help") | Some("-h") => print_usage(),
        Some(other) => {
            eprintln!("Unknown option: {}", other);
            print_usage();
            std::process::exit(2);
        }
    }
}
