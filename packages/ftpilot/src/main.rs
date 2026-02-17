mod app;
mod tui;

use clap::Parser;
use ftpilot_cli::ScanOpts;
use tui::AppResult;

#[derive(Parser)]
#[command(name = "ftpilot", about = "Interactive FTP scanner and browser")]
struct Cli {
    /// Existing scan results file (JSON/JSONL) to browse instead of live scanning
    scan_file: Option<String>,

    #[command(flatten)]
    scan: ScanOpts,
}

fn main() -> AppResult<()> {
    let cli = Cli::parse();

    // Live scanning requires root for masscan raw sockets
    if cli.scan_file.is_none() && !running_as_root() {
        eprintln!("error: live scanning requires root (masscan needs raw sockets)");
        std::process::exit(2);
    }

    let app = app::FtpApp::new(cli.scan_file.as_deref(), &cli.scan)?;
    tui::run(app)
}

fn running_as_root() -> bool {
    // Check real UID via /proc (Linux-only, no extra deps)
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .map(|uid| uid == "0")
        })
        .unwrap_or(false)
}
