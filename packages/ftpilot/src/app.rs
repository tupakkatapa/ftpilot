use std::sync::mpsc;
use std::time::Duration;

use crate::tui::{
    Action, App, AppResult, HelpPopup, SearchDirection, SearchPopup, SelectableList, Theme,
    WelcomePopup, render_header, status_line, yank,
};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    widgets::{Block, Borders, Paragraph},
};

use ftpilot_cli::{FileEntry, FtpConfig, HostResult, ScanOpts, ftp, scan};

/// Events sent from background tasks to the main TUI thread.
enum AppEvent {
    Scan(scan::ScanEvent),
    DirListed {
        ip: String,
        path: String,
        result: Result<Vec<FileEntry>, String>,
    },
    FileReady {
        name: String,
        result: Result<String, String>,
    },
    BatchDone {
        base_dir: String,
        ok: u64,
        fail: u64,
        first_name: Option<String>,
        total: usize,
    },
    CloneDone {
        ip: String,
        result: Result<u64, String>,
    },
    Refreshed {
        ip: String,
        result: Result<Vec<String>, String>,
    },
}

/// Tracks which background operation is in flight (at most one).
enum BgOp {
    BrowseRoot,
    DescendDir {
        prev_entries: Vec<FileEntry>,
        prev_path: String,
    },
    ViewFile,
    OpenFile,
    Download,
    Clone,
    Refresh,
}

const MAX_INLINE_FILES: usize = 6;
const DOWNLOADS_DIR: &str = "downloads";
const SCANS_DIR: &str = "scans";
const BRAND: &str = "ftpilot v0.1";

const HELP_BINDINGS: [(&str, &str); 17] = [
    ("j/k", "Navigate"),
    ("l/Enter", "Browse / View file"),
    ("h", "Back one level"),
    ("Esc/BS", "Back to IP list"),
    ("g/G", "Top/Bottom"),
    ("C-u/C-d", "Half page"),
    ("/", "Search"),
    ("n/N", "Next/Prev match"),
    ("v", "Mark item"),
    ("V", "Mark all / none"),
    ("s/Space", "Pause/Resume scan"),
    ("D", "Download / clone"),
    ("o", "Open with xdg-open"),
    ("r", "Refresh host"),
    ("y", "Yank to clipboard"),
    ("?", "Help"),
    ("q", "Quit"),
];

#[derive(Debug, Clone)]
pub struct HostEntry {
    pub ip: String,
    pub files: Vec<String>,
    pub browsed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum View {
    IpList,
    FileBrowser,
    TextViewer,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ScanState {
    Idle,
    Scanning,
    Paused,
    Error,
}

#[derive(Debug, Clone)]
enum PendingAction {
    CloneHost(String),
    DownloadEntries {
        ip: String,
        base_dir: String,
        entries: Vec<(FileEntry, String)>,
    },
}

fn epoch_id() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_else(|_| "0".to_string(), |d| d.as_secs().to_string())
}

fn format_host(entry: &HostEntry) -> String {
    let mark = if entry.browsed { " *" } else { "" };
    if entry.files.is_empty() {
        return format!("{:<16} (empty){mark}", entry.ip);
    }
    let preview: String = entry
        .files
        .iter()
        .take(MAX_INLINE_FILES)
        .map(|f| f.trim_start_matches('/').to_string())
        .collect::<Vec<_>>()
        .join("  ");
    let ellipsis = if entry.files.len() > MAX_INLINE_FILES {
        " ..."
    } else {
        ""
    };
    format!("{:<16} {preview}{ellipsis}{mark}", entry.ip)
}

fn format_file_entry(entry: &FileEntry) -> String {
    if entry.is_dir {
        format!("{}/", entry.name)
    } else {
        entry.name.clone()
    }
}

pub struct FtpApp {
    theme: Theme,
    session_id: String,
    ftp_config: FtpConfig,
    scan_config: scan::ScanConfig,
    hosts: SelectableList<HostEntry>,
    files: SelectableList<FileEntry>,
    view: View,
    current_ip: Option<String>,
    current_path: String,
    /// Stack of (path, entries) for navigating back with `h`
    dir_stack: Vec<(String, Vec<FileEntry>)>,
    show_help: bool,
    show_welcome: bool,
    search_mode: bool,
    status: String,
    tx: mpsc::Sender<AppEvent>,
    rx: mpsc::Receiver<AppEvent>,
    bg_op: Option<BgOp>,
    scan_state: ScanState,
    scan_discovered: usize,
    scan_probed: usize,
    scan_empty: usize,
    scan_failed: usize,
    scan_total_probe_ms: u64,
    scan_timeouts: usize,
    scan_pid: Option<u32>,
    scan_handle: Option<tokio::task::JoinHandle<()>>,
    runtime: Option<tokio::runtime::Runtime>,
    pending_action: Option<PendingAction>,
    text_lines: Vec<String>,
    text_scroll: usize,
    text_title: String,
    text_page_size: usize,
}

impl FtpApp {
    pub fn new(scan_file: Option<&str>, opts: &ScanOpts) -> AppResult<Self> {
        let runtime = tokio::runtime::Runtime::new()?;
        let (tx, rx) = mpsc::channel::<AppEvent>();

        let session_id = epoch_id();
        let ftp_config = opts.ftp_config();
        let scan_config = opts.to_scan_config();

        let mut hosts = Vec::new();
        let mut show_welcome = false;

        if let Some(path) = scan_file {
            // Load existing results — only keep hosts with files
            let content = std::fs::read_to_string(path)?;
            let results: Vec<HostResult> = if let Ok(r) = serde_json::from_str(&content) {
                r
            } else {
                content
                    .lines()
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect()
            };
            for host in results {
                hosts.push(HostEntry {
                    ip: host.ip,
                    files: host.files,
                    browsed: false,
                });
            }
        } else {
            // Live scan — show welcome popup before starting
            show_welcome = true;
        }

        Ok(Self {
            theme: Theme::default(),
            session_id,
            ftp_config,
            scan_config,
            hosts: SelectableList::new(hosts, format_host),
            files: SelectableList::new(Vec::new(), format_file_entry),
            view: View::IpList,
            current_ip: None,
            current_path: "/".to_string(),
            dir_stack: Vec::new(),
            show_help: false,
            show_welcome,
            search_mode: false,
            status: String::new(),
            tx,
            rx,
            bg_op: None,
            scan_state: ScanState::Idle,
            scan_discovered: 0,
            scan_probed: 0,
            scan_empty: 0,
            scan_failed: 0,
            scan_total_probe_ms: 0,
            scan_timeouts: 0,
            scan_pid: None,
            scan_handle: None,
            runtime: Some(runtime),
            pending_action: None,
            text_lines: Vec::new(),
            text_scroll: 0,
            text_title: String::new(),
            text_page_size: 20,
        })
    }

    fn start_scan(&mut self) {
        ftp::init_log(&self.session_id);
        let Some(ref rt) = self.runtime else { return };
        let _guard = rt.enter();

        let (async_tx, mut async_rx) = tokio::sync::mpsc::unbounded_channel();

        // Bridge async scan events -> sync AppEvent channel
        let bridge_tx = self.tx.clone();
        rt.spawn(async move {
            while let Some(event) = async_rx.recv().await {
                let _ = bridge_tx.send(AppEvent::Scan(event));
            }
        });

        match scan::run_scan_live(self.scan_config.clone(), async_tx) {
            Ok((handle, pid)) => {
                self.scan_handle = Some(handle);
                self.scan_pid = Some(pid);
                self.scan_state = ScanState::Scanning;
                self.status = "Waiting for hosts...".to_string();
            }
            Err(e) => {
                self.status = format!("Failed to start scan: {e}");
                self.scan_state = ScanState::Error;
            }
        }
    }

    fn pause_scan(&mut self) {
        if let Some(pid) = self.scan_pid {
            let _ = std::process::Command::new("kill")
                .args(["-STOP", &pid.to_string()])
                .output();
            self.scan_state = ScanState::Paused;
            self.status = "Scan paused".to_string();
        }
    }

    fn resume_scan(&mut self) {
        if let Some(pid) = self.scan_pid {
            let _ = std::process::Command::new("kill")
                .args(["-CONT", &pid.to_string()])
                .output();
            self.scan_state = ScanState::Scanning;
            self.status = self.scan_status_line();
        }
    }

    fn update_host(&mut self, ip: &str, f: impl FnOnce(&mut HostEntry)) {
        if let Some(idx) = self.hosts.find_index(|e| e.ip == ip) {
            self.hosts.mutate(idx, f);
        }
    }

    fn spawn_bg<F>(&self, f: F)
    where
        F: FnOnce(mpsc::Sender<AppEvent>) + Send + 'static,
    {
        let tx = self.tx.clone();
        if let Some(ref rt) = self.runtime {
            rt.spawn_blocking(move || f(tx));
        }
    }

    fn drain_events(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AppEvent::Scan(scan_event) => self.handle_scan_event(scan_event),
                AppEvent::DirListed { ip, path, result } => {
                    self.handle_dir_listed(&ip, path, result);
                }
                AppEvent::FileReady { name, result } => self.handle_file_ready(&name, result),
                AppEvent::BatchDone {
                    base_dir,
                    ok,
                    fail,
                    first_name,
                    total,
                } => self.handle_batch_done(&base_dir, ok, fail, first_name.as_deref(), total),
                AppEvent::CloneDone { ip, result } => self.handle_clone_done(&ip, result),
                AppEvent::Refreshed { ip, result } => self.handle_refreshed(&ip, result),
            }
        }
    }

    fn handle_scan_event(&mut self, event: scan::ScanEvent) {
        match event {
            scan::ScanEvent::Discovered(_) => {
                self.scan_discovered += 1;
            }
            scan::ScanEvent::Probed {
                result,
                duration_ms,
            } => {
                self.scan_probed += 1;
                self.scan_total_probe_ms += duration_ms;
                if result.files.is_empty() {
                    self.scan_empty += 1;
                } else {
                    self.hosts.push(HostEntry {
                        ip: result.ip,
                        files: result.files,
                        browsed: false,
                    });
                }
                if self.view == View::IpList && self.scan_state == ScanState::Scanning {
                    self.status = self.scan_status_line();
                }
            }
            scan::ScanEvent::ProbeFailed {
                duration_ms,
                timed_out,
                ..
            } => {
                self.scan_failed += 1;
                self.scan_total_probe_ms += duration_ms;
                if timed_out {
                    self.scan_timeouts += 1;
                }
                if self.view == View::IpList && self.scan_state == ScanState::Scanning {
                    self.status = self.scan_status_line();
                }
            }
            scan::ScanEvent::Error(msg) => {
                self.status = format!("Error: {msg}");
                self.scan_state = ScanState::Error;
            }
            scan::ScanEvent::Done => {
                if self.scan_state != ScanState::Error {
                    self.status = format!("Scan complete: {}", self.scan_status_line());
                }
                self.scan_state = ScanState::Idle;
            }
        }
    }

    fn handle_dir_listed(
        &mut self,
        ip: &str,
        path: String,
        result: Result<Vec<FileEntry>, String>,
    ) {
        match self.bg_op.take() {
            Some(BgOp::BrowseRoot) => match result {
                Ok(entries) => {
                    self.files = SelectableList::new(entries, format_file_entry);
                    self.current_ip = Some(ip.to_string());
                    self.current_path = "/".to_string();
                    self.dir_stack.clear();
                    self.status = format!("/ on {ip}");
                    self.view = View::FileBrowser;
                    self.update_host(ip, |e| {
                        e.browsed = true;
                    });
                }
                Err(e) => {
                    self.status = format!("Failed to list {ip}: {e}");
                }
            },
            Some(BgOp::DescendDir {
                prev_entries,
                prev_path,
            }) => match result {
                Ok(entries) => {
                    if entries.is_empty() {
                        self.status = format!("{path} is empty");
                    } else {
                        self.dir_stack.push((prev_path, prev_entries));
                        self.current_path = path;
                        self.files = SelectableList::new(entries, format_file_entry);
                        if let Some(ref ip) = self.current_ip {
                            self.status = format!("{} on {ip}", self.current_path);
                        }
                    }
                }
                Err(e) => {
                    self.status = format!("Failed: {e}");
                }
            },
            _ => {}
        }
    }

    fn handle_file_ready(&mut self, name: &str, result: Result<String, String>) {
        let bg_op = self.bg_op.take();
        match result {
            Ok(local_path) => match bg_op {
                Some(BgOp::ViewFile) => match std::fs::read(&local_path) {
                    Ok(data) => {
                        if let Ok(text) = String::from_utf8(data) {
                            self.text_lines = text.lines().map(String::from).collect();
                            self.text_scroll = 0;
                            let lines = self.text_lines.len();
                            name.clone_into(&mut self.text_title);
                            self.view = View::TextViewer;
                            self.status = format!("{} ({lines} lines)", self.text_title);
                        } else {
                            self.status = format!("{name} is binary (o to open externally)");
                        }
                    }
                    Err(e) => {
                        self.status = format!("Read failed: {e}");
                    }
                },
                Some(BgOp::OpenFile) => {
                    self.status = format!("Opening {name}...");
                    match std::process::Command::new("xdg-open")
                        .arg(&local_path)
                        .spawn()
                    {
                        Ok(_) => {}
                        Err(e) => self.status = format!("Failed to open: {e}"),
                    }
                }
                _ => {}
            },
            Err(e) => {
                self.status = format!("Download failed: {e}");
            }
        }
    }

    fn handle_batch_done(
        &mut self,
        base_dir: &str,
        ok: u64,
        fail: u64,
        first_name: Option<&str>,
        total: usize,
    ) {
        self.bg_op = None;
        self.files.clear_marks();
        if total == 1 {
            if let Some(name) = first_name {
                if fail == 0 {
                    self.status = format!("Downloaded {name} to {base_dir}/");
                } else {
                    self.status = format!("Failed to download {name}");
                }
            }
        } else if fail == 0 {
            self.status = format!("Downloaded {ok} files to {base_dir}/");
        } else {
            self.status = format!("Downloaded {ok} files, {fail} failed");
        }
    }

    fn handle_clone_done(&mut self, ip: &str, result: Result<u64, String>) {
        self.bg_op = None;
        match result {
            Ok(count) => {
                self.status = format!("Cloned {count} files from {ip}");
            }
            Err(e) => {
                self.status = format!("Clone failed: {e}");
            }
        }
    }

    fn handle_refreshed(&mut self, ip: &str, result: Result<Vec<String>, String>) {
        self.bg_op = None;
        match result {
            Ok(files) => {
                self.update_host(ip, |entry| {
                    entry.files = files;
                });
                self.status = format!("Refreshed {ip}");
            }
            Err(err) => {
                self.status = format!("Refresh failed: {err}");
            }
        }
    }

    fn remote_path(&self, name: &str) -> String {
        if self.current_path == "/" {
            format!("/{name}")
        } else {
            format!("{}/{name}", self.current_path)
        }
    }

    fn open_file_browser(&mut self) {
        let Some(entry) = self.hosts.selected() else {
            return;
        };
        let ip = entry.ip.clone();

        self.status = format!("Listing / on {ip}...");
        self.bg_op = Some(BgOp::BrowseRoot);
        let config = self.ftp_config.clone();
        self.spawn_bg(move |tx| {
            let result = ftp::list_dir(&ip, "/", &config).map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::DirListed {
                ip,
                path: "/".to_string(),
                result,
            });
        });
    }

    fn descend_into_dir(&mut self) {
        let Some(entry) = self.files.selected().cloned() else {
            return;
        };
        let Some(ref ip) = self.current_ip else {
            return;
        };

        if !entry.is_dir {
            self.status = format!("{} is a file (D to download)", entry.name);
            return;
        }

        let new_path = self.remote_path(&entry.name);
        let ip = ip.clone();
        let prev_entries = self.files.items().to_vec();
        let prev_path = self.current_path.clone();
        self.status = format!("Listing {new_path} on {ip}...");
        self.bg_op = Some(BgOp::DescendDir {
            prev_entries,
            prev_path,
        });
        let config = self.ftp_config.clone();
        let path = new_path.clone();
        self.spawn_bg(move |tx| {
            let result = ftp::list_dir(&ip, &path, &config).map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::DirListed {
                ip,
                path: new_path,
                result,
            });
        });
    }

    fn go_up_directory(&mut self) {
        if let Some((prev_path, prev_entries)) = self.dir_stack.pop() {
            self.current_path = prev_path;
            self.files = SelectableList::new(prev_entries, format_file_entry);
            if let Some(ref ip) = self.current_ip {
                self.status = format!("{} on {ip}", self.current_path);
            }
        } else {
            // At root level, go back to IP list
            self.go_to_ip_list();
        }
    }

    fn go_to_ip_list(&mut self) {
        self.view = View::IpList;
        self.current_ip = None;
        self.current_path = "/".to_string();
        self.dir_stack.clear();
        match self.scan_state {
            ScanState::Scanning => self.status = self.scan_status_line(),
            ScanState::Paused => self.status = "Scan paused".to_string(),
            ScanState::Idle | ScanState::Error => self.status.clear(),
        }
    }

    fn download_selected(&mut self) {
        if self.view == View::IpList {
            self.request_clone_host();
            return;
        }
        let Some(ref ip) = self.current_ip else {
            return;
        };
        let ip = ip.clone();
        let base_dir = format!("{DOWNLOADS_DIR}/{ip}");

        // Collect entries to download: marked items, or current if none marked
        let entries: Vec<FileEntry> = if self.files.marked_indices().is_empty() {
            self.files.selected().cloned().into_iter().collect()
        } else {
            self.files.marked_items().into_iter().cloned().collect()
        };

        if entries.is_empty() {
            return;
        }

        // Build (entry, remote_path) pairs
        let items: Vec<(FileEntry, String)> = entries
            .into_iter()
            .map(|e| {
                let remote = self.remote_path(&e.name);
                (e, remote)
            })
            .collect();

        let has_dir = items.iter().any(|(e, _)| e.is_dir);
        let count = items.len();

        // Confirm for directories or multiple items
        if has_dir || count > 1 {
            let desc = if count == 1 {
                items[0].0.name.clone()
            } else {
                format!("{count} items")
            };
            self.status = format!("Download {desc}? (y/n)");
            self.pending_action = Some(PendingAction::DownloadEntries {
                ip,
                base_dir,
                entries: items,
            });
            return;
        }

        // Single file — download immediately
        self.start_download_batch(&ip, &base_dir, items);
    }

    fn request_clone_host(&mut self) {
        let Some(entry) = self.hosts.selected() else {
            return;
        };
        let ip = entry.ip.clone();
        self.status = format!("Clone {ip}? (y/n)");
        self.pending_action = Some(PendingAction::CloneHost(ip));
    }

    fn execute_pending(&mut self) {
        let Some(action) = self.pending_action.take() else {
            return;
        };
        match action {
            PendingAction::CloneHost(ip) => {
                self.status = format!("Cloning {ip}...");
                self.bg_op = Some(BgOp::Clone);
                let output_dir = format!("{DOWNLOADS_DIR}/{ip}");
                let config = self.ftp_config.clone();
                self.spawn_bg(move |tx| {
                    let _ = std::fs::create_dir_all(&output_dir);
                    let result = ftpilot_cli::clone::clone_host(&ip, "/", &output_dir, &config)
                        .map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::CloneDone { ip, result });
                });
            }
            PendingAction::DownloadEntries {
                ip,
                base_dir,
                entries,
            } => {
                self.start_download_batch(&ip, &base_dir, entries);
            }
        }
    }

    fn start_download_batch(&mut self, ip: &str, base_dir: &str, items: Vec<(FileEntry, String)>) {
        let total = items.len();
        let first_name = items.first().map(|(e, _)| e.name.clone());
        self.status = if total == 1 {
            format!("Downloading {}...", first_name.as_deref().unwrap_or("?"))
        } else {
            format!("Downloading {total} items...")
        };
        self.bg_op = Some(BgOp::Download);
        let ip = ip.to_string();
        let base_dir = base_dir.to_string();
        let config = self.ftp_config.clone();
        self.spawn_bg(move |tx| {
            let (ok, fail) = ftp::download_batch(&ip, &base_dir, &items, &config)
                .unwrap_or((0, items.len() as u64));
            let _ = tx.send(AppEvent::BatchDone {
                base_dir,
                ok,
                fail,
                first_name,
                total,
            });
        });
    }

    fn yank_selected(&mut self) {
        let text = match self.view {
            View::IpList => self.hosts.selected().map(|e| e.ip.clone()),
            View::FileBrowser => self.files.selected().map(|e| e.name.clone()),
            View::TextViewer => Some(self.text_title.clone()),
        };
        if let Some(text) = text {
            if yank(&text) {
                self.status = format!("Yanked: {text}");
            } else {
                self.status = "Yank failed".to_string();
            }
        }
    }

    fn open_selected(&mut self) {
        if self.view != View::FileBrowser {
            return;
        }
        let Some(entry) = self.files.selected().cloned() else {
            return;
        };
        if entry.is_dir {
            self.status = format!("{} is a directory", entry.name);
            return;
        }
        let Some(ip) = self.current_ip.clone() else {
            return;
        };
        let remote_path = self.remote_path(&entry.name);
        let name = entry.name.clone();

        self.status = format!("Downloading {name}...");
        self.bg_op = Some(BgOp::OpenFile);
        let base_dir = format!("{DOWNLOADS_DIR}/{ip}");
        let config = self.ftp_config.clone();
        self.spawn_bg(move |tx| {
            let result = ftp::download_file(&ip, &remote_path, &base_dir, &config)
                .map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::FileReady { name, result });
        });
    }

    fn view_file(&mut self) {
        let Some(entry) = self.files.selected().cloned() else {
            return;
        };
        if entry.is_dir {
            self.descend_into_dir();
            return;
        }
        let Some(ip) = self.current_ip.clone() else {
            return;
        };
        let remote_path = self.remote_path(&entry.name);
        let name = entry.name.clone();

        self.status = format!("Downloading {name}...");
        self.bg_op = Some(BgOp::ViewFile);
        let base_dir = format!("{DOWNLOADS_DIR}/{ip}");
        let config = self.ftp_config.clone();
        self.spawn_bg(move |tx| {
            let result = ftp::download_file(&ip, &remote_path, &base_dir, &config)
                .map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::FileReady { name, result });
        });
    }

    fn refresh_selected(&mut self) {
        let Some(entry) = self.hosts.selected() else {
            return;
        };
        let ip = entry.ip.clone();
        self.status = format!("Re-probing {ip}...");
        self.bg_op = Some(BgOp::Refresh);
        let config = self.ftp_config.clone();
        self.spawn_bg(move |tx| {
            let result = ftp::tree_host(&ip, 0, &config).map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::Refreshed { ip, result });
        });
    }

    fn handle_search_action(&mut self, action: Action) {
        let query_empty = match self.view {
            View::IpList => self.hosts.search_query().is_empty(),
            View::FileBrowser | View::TextViewer => self.files.search_query().is_empty(),
        };

        match action {
            Action::Back | Action::BackAll => {
                if query_empty {
                    self.clear_search();
                } else {
                    match self.view {
                        View::IpList => self.hosts.search_pop(),
                        View::FileBrowser | View::TextViewer => self.files.search_pop(),
                    }
                }
            }
            Action::Quit => self.clear_search(),
            Action::Select => {
                self.search_mode = false;
                let info = match self.view {
                    View::IpList => self.hosts.match_info(),
                    View::FileBrowser | View::TextViewer => self.files.match_info(),
                };
                if let Some((cur, total)) = info {
                    self.status = format!("Match {cur}/{total}");
                }
            }
            Action::Char(c) => match self.view {
                View::IpList => self.hosts.search_push(c),
                View::FileBrowser | View::TextViewer => self.files.search_push(c),
            },
            _ => {}
        }
    }

    fn clear_search(&mut self) {
        match self.view {
            View::IpList => self.hosts.clear_search(),
            View::FileBrowser | View::TextViewer => self.files.clear_search(),
        }
        self.search_mode = false;
    }

    /// Save scan results as JSONL to `scans/` directory.
    fn save_results(&self) {
        use std::io::Write;

        let hosts = self.hosts.items();
        if hosts.is_empty() {
            return;
        }
        let _ = std::fs::create_dir_all(SCANS_DIR);

        let path = format!("{SCANS_DIR}/{}.jsonl", self.session_id);
        let Ok(mut file) = std::fs::File::create(&path) else {
            return;
        };
        for host in hosts {
            let result = HostResult {
                ip: host.ip.clone(),
                files: host.files.clone(),
            };
            if let Ok(json) = serde_json::to_string(&result) {
                let _ = writeln!(file, "{json}");
            }
        }
        ftp::fix_permissions_recursive(SCANS_DIR);
    }

    fn handle_text_viewer_action(&mut self, action: Action) -> bool {
        match action {
            Action::Quit => {
                self.save_results();
                return false;
            }
            Action::Back | Action::BackAll => {
                self.view = View::FileBrowser;
                if let Some(ref ip) = self.current_ip {
                    self.status = format!("{} on {ip}", self.current_path);
                }
            }
            Action::Down => {
                let max = self.text_lines.len().saturating_sub(1);
                self.text_scroll = (self.text_scroll + 1).min(max);
            }
            Action::Up => self.text_scroll = self.text_scroll.saturating_sub(1),
            Action::Top => self.text_scroll = 0,
            Action::Bottom => self.text_scroll = self.text_lines.len().saturating_sub(1),
            Action::PageDown => {
                let max = self.text_lines.len().saturating_sub(1);
                self.text_scroll = (self.text_scroll + self.text_page_size / 2).min(max);
            }
            Action::PageUp => {
                self.text_scroll = self.text_scroll.saturating_sub(self.text_page_size / 2);
            }
            Action::FullPageDown => {
                let max = self.text_lines.len().saturating_sub(1);
                self.text_scroll = (self.text_scroll + self.text_page_size).min(max);
            }
            Action::FullPageUp => {
                self.text_scroll = self.text_scroll.saturating_sub(self.text_page_size);
            }
            _ => {}
        }
        true
    }

    fn handle_list_action(&mut self, action: Action) -> bool {
        match action {
            Action::Quit => {
                self.save_results();
                return false;
            }
            Action::Help => self.show_help = true,
            Action::Down => match self.view {
                View::IpList => self.hosts.next(),
                _ => self.files.next(),
            },
            Action::Up => match self.view {
                View::IpList => self.hosts.previous(),
                _ => self.files.previous(),
            },
            Action::Top => match self.view {
                View::IpList => self.hosts.first(),
                _ => self.files.first(),
            },
            Action::Bottom => match self.view {
                View::IpList => self.hosts.last(),
                _ => self.files.last(),
            },
            Action::PageUp => match self.view {
                View::IpList => self.hosts.half_page_up(),
                _ => self.files.half_page_up(),
            },
            Action::PageDown => match self.view {
                View::IpList => self.hosts.half_page_down(),
                _ => self.files.half_page_down(),
            },
            Action::FullPageUp => match self.view {
                View::IpList => self.hosts.page_up(),
                _ => self.files.page_up(),
            },
            Action::FullPageDown => match self.view {
                View::IpList => self.hosts.page_down(),
                _ => self.files.page_down(),
            },
            Action::Select => match self.view {
                View::IpList => self.open_file_browser(),
                _ => self.view_file(),
            },
            Action::Back => {
                if self.view == View::FileBrowser {
                    self.go_up_directory();
                }
            }
            Action::BackAll => {
                if self.view == View::FileBrowser {
                    self.go_to_ip_list();
                }
            }
            Action::Search => {
                match self.view {
                    View::IpList => self.hosts.start_search(SearchDirection::Forward),
                    _ => self.files.start_search(SearchDirection::Forward),
                }
                self.search_mode = true;
            }
            Action::SearchNext => match self.view {
                View::IpList => self.hosts.next_match(),
                _ => self.files.next_match(),
            },
            Action::SearchPrev => match self.view {
                View::IpList => self.hosts.prev_match(),
                _ => self.files.prev_match(),
            },
            Action::ToggleMark => match self.view {
                View::IpList => self.hosts.toggle_mark(),
                _ => self.files.toggle_mark(),
            },
            Action::ToggleMarkAll => match self.view {
                View::IpList => self.hosts.toggle_mark_all(),
                _ => self.files.toggle_mark_all(),
            },
            Action::ToggleScan => {
                if self.view == View::IpList {
                    match self.scan_state {
                        ScanState::Scanning => self.pause_scan(),
                        ScanState::Paused => self.resume_scan(),
                        ScanState::Idle | ScanState::Error => {}
                    }
                }
            }
            Action::Yank => self.yank_selected(),
            Action::Refresh => self.refresh_selected(),
            Action::Download => self.download_selected(),
            Action::Open => self.open_selected(),
            _ => {}
        }
        true
    }

    fn scan_status_line(&self) -> String {
        let found = self.hosts.items().len();
        let completed = self.scan_probed + self.scan_failed;
        let timeout = if self.scan_timeouts > 0 {
            format!(" ({} t/o)", self.scan_timeouts)
        } else {
            String::new()
        };
        #[allow(clippy::cast_precision_loss)] // display-only average, precision loss irrelevant
        let avg = if completed > 0 {
            let secs = self.scan_total_probe_ms as f64 / completed as f64 / 1000.0;
            format!(" ~{secs:.1}s/host")
        } else {
            String::new()
        };
        format!(
            "{found} found, {} empty, {} denied{timeout}{avg}",
            self.scan_empty, self.scan_failed,
        )
    }

    fn render_content(&mut self, frame: &mut Frame, area: ratatui::layout::Rect) {
        let header_area = ratatui::layout::Rect { height: 1, ..area };
        let body_area = ratatui::layout::Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1),
            ..area
        };

        let is_scan_tab = self.view == View::IpList;
        let tabs: [(&str, bool); 2] = [("Scan", is_scan_tab), ("Browse", !is_scan_tab)];
        render_header(frame, header_area, &tabs, BRAND, &self.theme);

        match self.view {
            View::IpList => {
                self.hosts.render_body(frame, body_area, &self.theme, true);
            }
            View::FileBrowser => {
                self.files.render_body(frame, body_area, &self.theme, true);
            }
            View::TextViewer => {
                self.text_page_size = body_area.height.saturating_sub(2) as usize;
                let border_style = self.theme.border_focused();
                let text: String = self
                    .text_lines
                    .iter()
                    .skip(self.text_scroll)
                    .take(self.text_page_size)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                let block = Block::default()
                    .borders(Borders::ALL)
                    .border_type(Theme::BORDER_TYPE)
                    .border_style(border_style);
                frame.render_widget(Paragraph::new(text).block(block), body_area);
            }
        }
    }
}

impl Drop for FtpApp {
    fn drop(&mut self) {
        // Resume then kill masscan — a stopped process ignores SIGTERM
        if let Some(pid) = self.scan_pid {
            let pid_str = pid.to_string();
            let _ = std::process::Command::new("kill")
                .args(["-CONT", &pid_str])
                .output();
            let _ = std::process::Command::new("kill").arg(&pid_str).output();
        }
        if let Some(handle) = self.scan_handle.take() {
            handle.abort();
        }
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_millis(200));
        }
        // Fix ownership of created directories for sudo runs
        ftp::fix_permissions_recursive(ftp::LOGS_DIR);
        ftp::fix_permissions_recursive(SCANS_DIR);
        ftp::fix_permissions_recursive(DOWNLOADS_DIR);
    }
}

impl App for FtpApp {
    fn input_mode(&self) -> bool {
        self.search_mode
    }

    fn tick(&mut self) -> AppResult<()> {
        self.drain_events();
        Ok(())
    }

    fn handle_action(&mut self, action: Action) -> AppResult<bool> {
        // Welcome popup — Enter to start scanning, q to quit
        if self.show_welcome {
            match action {
                Action::Select => {
                    self.show_welcome = false;
                    self.start_scan();
                }
                Action::Help => self.show_help = !self.show_help,
                Action::Quit => return Ok(false),
                _ => {}
            }
            return Ok(true);
        }
        // While a background operation is running, only allow quit and help
        if self.bg_op.is_some() {
            if matches!(action, Action::Quit) {
                self.save_results();
                return Ok(false);
            }
            if matches!(action, Action::Help) {
                self.show_help = !self.show_help;
            }
            return Ok(true);
        }
        if self.pending_action.is_some() {
            if matches!(action, Action::Char('y' | 'Y')) {
                self.execute_pending();
            } else {
                self.pending_action = None;
                self.status = "Cancelled".to_string();
            }
            return Ok(true);
        }
        if self.search_mode {
            self.handle_search_action(action);
            return Ok(true);
        }
        if self.show_help {
            if matches!(
                action,
                Action::Help | Action::Back | Action::BackAll | Action::Quit
            ) {
                self.show_help = false;
            }
            return Ok(true);
        }
        let cont = if self.view == View::TextViewer {
            self.handle_text_viewer_action(action)
        } else {
            self.handle_list_action(action)
        };
        Ok(cont)
    }

    fn render(&mut self, frame: &mut Frame) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(5), Constraint::Length(3)])
            .split(frame.area());

        self.render_content(frame, chunks[0]);

        let status_block = Block::default()
            .borders(Borders::ALL)
            .border_type(Theme::BORDER_TYPE)
            .border_style(self.theme.border());
        frame.render_widget(
            Paragraph::new(status_line(&self.status, &self.theme)).block(status_block),
            chunks[1],
        );

        if self.show_help {
            HelpPopup::render(frame, &HELP_BINDINGS, &self.theme);
        }
        if self.search_mode {
            let (title, query, info) = match self.view {
                View::IpList => (
                    " Search Hosts ",
                    self.hosts.search_query(),
                    self.hosts.match_info(),
                ),
                _ => (
                    " Search Files ",
                    self.files.search_query(),
                    self.files.match_info(),
                ),
            };
            SearchPopup::render(frame, title, query, info, &self.theme);
        }
        if self.show_welcome {
            WelcomePopup::render(frame, &self.theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_host(ip: &str, files: Vec<String>) -> HostEntry {
        HostEntry {
            ip: ip.to_string(),
            files,
            browsed: false,
        }
    }

    #[test]
    fn format_host_with_files() {
        let host = make_host("1.2.3.4", vec!["/pub".to_string(), "/incoming".to_string()]);
        assert_eq!(format_host(&host), "1.2.3.4          pub  incoming");
    }

    #[test]
    fn format_host_many_files_truncated() {
        let files: Vec<String> = (0..10).map(|i| format!("/file{i}")).collect();
        let host = make_host("1.2.3.4", files);
        let formatted = format_host(&host);
        assert!(formatted.contains("..."));
        assert!(formatted.contains("file5"));
        assert!(!formatted.contains("file6"));
    }

    #[test]
    fn format_host_browsed() {
        let mut host = make_host("1.2.3.4", vec!["/pub".to_string()]);
        host.browsed = true;
        assert!(format_host(&host).ends_with(" *"));
    }

    #[test]
    fn format_host_empty() {
        let host = make_host("1.2.3.4", Vec::new());
        assert_eq!(format_host(&host), "1.2.3.4          (empty)");
    }

    #[test]
    fn format_file_entry_dir() {
        let entry = FileEntry {
            name: "pub".to_string(),
            is_dir: true,
        };
        assert_eq!(format_file_entry(&entry), "pub/");
    }

    #[test]
    fn format_file_entry_file() {
        let entry = FileEntry {
            name: "readme.txt".to_string(),
            is_dir: false,
        };
        assert_eq!(format_file_entry(&entry), "readme.txt");
    }
}
