use std::fs::OpenOptions;
use std::io::Write;
use std::net::ToSocketAddrs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use suppaftp::FtpStream;

use crate::FtpConfig;

pub const LOGS_DIR: &str = "logs";

/// Process-wide log file handle, opened once via [`init_log`] and reused for all writes.
/// Logging is a no-op until [`init_log`] is called.
static LOG_HANDLE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

/// Initialize logging to `logs/{id}.log`. Must be called before the first [`log`] call.
/// Subsequent calls are ignored (the first ID wins).
pub fn init_log(id: &str) {
    let _ = LOG_HANDLE.get_or_init(|| {
        std::fs::create_dir_all(LOGS_DIR).ok()?;
        let path = format!("{LOGS_DIR}/{id}.log");
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(Mutex::new)
    });
}

fn log(msg: &str) {
    if let Some(Some(mutex)) = LOG_HANDLE.get()
        && let Ok(mut f) = mutex.lock()
    {
        let _ = writeln!(f, "{msg}");
    }
}

/// Fix ownership of a path when running under sudo.
///
/// Detects `SUDO_UID`/`SUDO_GID` and chowns so the real user can manage files.
pub fn fix_permissions(path: &str) {
    if let (Ok(uid), Ok(gid)) = (std::env::var("SUDO_UID"), std::env::var("SUDO_GID")) {
        let _ = std::process::Command::new("chown")
            .args([&format!("{uid}:{gid}"), path])
            .output();
    }
}

/// Recursively fix ownership of a directory tree when running under sudo.
pub fn fix_permissions_recursive(path: &str) {
    if let (Ok(uid), Ok(gid)) = (std::env::var("SUDO_UID"), std::env::var("SUDO_GID")) {
        let _ = std::process::Command::new("chown")
            .args(["-R", &format!("{uid}:{gid}"), path])
            .output();
    }
}

/// Stream a remote file to a local path using `retr_as_stream`.
///
/// Creates parent directories automatically. Streams in chunks via `io::copy`,
/// never buffering the entire file in memory.
///
/// # Errors
/// Returns an error if the stream, file creation, or copy fails.
pub(crate) fn stream_to_file(
    ftp: &mut FtpStream,
    remote_path: &str,
    local_path: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if let Some(parent) = local_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut reader = ftp.retr_as_stream(remote_path)?;
    let mut file = std::fs::File::create(local_path)?;
    let copy_result = std::io::copy(&mut reader, &mut file);
    // Always finalize to keep the control channel clean for connection reuse
    let finalize_result = ftp.finalize_retr_stream(reader);
    // Report copy error (root cause) before finalize error (consequence)
    copy_result?;
    finalize_result?;
    Ok(())
}

/// An entry from an FTP directory listing.
#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
}

/// Resolve an IP or hostname to a `SocketAddr` on port 21.
///
/// # Errors
/// Returns an error if DNS resolution fails or no addresses are returned.
pub fn resolve_addr(
    ip: &str,
) -> Result<std::net::SocketAddr, Box<dyn std::error::Error + Send + Sync>> {
    let addr_str = format!("{ip}:21");
    addr_str
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| format!("could not resolve {addr_str}").into())
}

/// Parse a single line of FTP LIST output into a `FileEntry`.
///
/// Handles Unix-style (`drwxr-xr-x ...`), Windows/IIS-style
/// (`01-05-26  03:32PM  <DIR>  name`), and falls back to treating the
/// line as a raw filename. Filters out `.`, `..`, `total` lines, and
/// rejects names containing path traversal sequences.
#[must_use]
pub fn parse_list_entry(line: &str) -> Option<FileEntry> {
    let line = line.trim();
    if line.is_empty() || line.starts_with("total ") {
        return None;
    }

    // Unix-style: first char indicates entry type (d, -, l, c, b, p, s)
    let first = line.chars().next()?;
    if matches!(first, 'd' | '-' | 'l' | 'c' | 'b' | 'p' | 's') && line.len() > 10 {
        // Definitely a Unix listing — parse or discard (no fallback)
        return parse_unix_entry(line, first).filter(|e| safe_name(&e.name));
    }

    // Windows/IIS-style: "MM-DD-YY  HH:MMAM  <DIR>  name" or "MM-DD-YY  HH:MMAM  size  name"
    if first.is_ascii_digit() && line.contains("  ") {
        return parse_windows_entry(line).filter(|e| safe_name(&e.name));
    }

    // Fallback: treat as raw filename (NLST-style or non-standard servers)
    let name = line.trim_start_matches("./");
    if !name.is_empty() && name != "." && name != ".." && safe_name(name) {
        // Assume directory for unknown entries (user can try to descend)
        return Some(FileEntry {
            name: name.to_string(),
            is_dir: true,
        });
    }

    None
}

/// Reject filenames that could escape the download directory.
fn safe_name(name: &str) -> bool {
    !name.starts_with('/')
        && !name.contains("/../")
        && !name.starts_with("../")
        && !name.ends_with("/..")
        && name != ".."
}

fn parse_unix_entry(line: &str, first: char) -> Option<FileEntry> {
    let is_dir = first == 'd';
    // Skip 8 whitespace-separated fields to reach the filename
    let mut field_count = 0;
    let mut in_ws = true;
    for (i, ch) in line.char_indices() {
        if ch.is_whitespace() {
            if !in_ws {
                field_count += 1;
                in_ws = true;
                if field_count == 8 {
                    let name = line[i..].trim_start();
                    // Strip symlink target: "name -> target"
                    let name = name.split(" -> ").next().unwrap_or(name);
                    if name.is_empty() || name == "." || name == ".." {
                        return None;
                    }
                    return Some(FileEntry {
                        name: name.to_string(),
                        is_dir,
                    });
                }
            }
        } else {
            in_ws = false;
        }
    }
    None
}

/// Parse Windows/IIS FTP listing format.
///
/// Examples:
/// - `01-05-26  03:32PM       <DIR>          dirname`
/// - `12-29-25  07:04PM              3526945 filename.ext`
fn parse_windows_entry(line: &str) -> Option<FileEntry> {
    // Directory: contains <DIR> marker
    if let Some(dir_pos) = line.find("<DIR>") {
        let name = line[dir_pos + 5..].trim();
        if name.is_empty() || name == "." || name == ".." {
            return None;
        }
        return Some(FileEntry {
            name: name.to_string(),
            is_dir: true,
        });
    }

    // File: "date  time  size  name..."
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() >= 4 {
        let name = fields[3..].join(" ");
        if name.is_empty() || name == "." || name == ".." {
            return None;
        }
        return Some(FileEntry {
            name,
            is_dir: false,
        });
    }

    None
}

/// Check if an error indicates a data-connection failure (passive mode broken).
///
/// When this happens, all listing strategies will fail the same way, so
/// retrying is pointless and wastes ~90s per attempt on the OS TCP timeout.
fn is_data_connection_error(e: &suppaftp::FtpError) -> bool {
    let msg = e.to_string();
    msg.contains("timed out")
        || msg.contains("Connection reset")
        || msg.contains("Connection refused")
        || msg.contains("425 ")
        || msg.contains("Resource temporarily unavailable")
}

/// Try multiple listing strategies for maximum server compatibility.
///
/// Strategy order:
/// 1. `LIST` (no args) — what curl does
/// 2. `LIST /` — explicit root
/// 3. `NLST` (no args) — simpler command, wider support
///
/// Bails early if the first failure is a data-connection error (timeout,
/// reset, 425) since subsequent strategies will fail identically.
fn fetch_root_listing(ftp: &mut FtpStream, ip: &str) -> Vec<String> {
    // Strategy 1: LIST with no args (most compatible, matches curl)
    match ftp.list(None) {
        Ok(lines) if !lines.is_empty() => {
            log(&format!(
                "  {ip}: LIST (no args) returned {} lines",
                lines.len()
            ));
            return lines;
        }
        Ok(_) => log(&format!("  {ip}: LIST (no args) returned empty")),
        Err(e) => {
            log(&format!("  {ip}: LIST (no args) failed: {e}"));
            if is_data_connection_error(&e) {
                log(&format!("  {ip}: data connection broken, skipping retries"));
                return Vec::new();
            }
        }
    }

    // Strategy 2: LIST /
    match ftp.list(Some("/")) {
        Ok(lines) if !lines.is_empty() => {
            log(&format!("  {ip}: LIST / returned {} lines", lines.len()));
            return lines;
        }
        Ok(_) => log(&format!("  {ip}: LIST / returned empty")),
        Err(e) => {
            log(&format!("  {ip}: LIST / failed: {e}"));
            if is_data_connection_error(&e) {
                log(&format!("  {ip}: data connection broken, skipping retries"));
                return Vec::new();
            }
        }
    }

    // Strategy 3: NLST (no args)
    match ftp.nlst(None) {
        Ok(lines) if !lines.is_empty() => {
            log(&format!(
                "  {ip}: NLST (no args) returned {} lines",
                lines.len()
            ));
            return lines;
        }
        Ok(_) => log(&format!("  {ip}: NLST (no args) returned empty")),
        Err(e) => log(&format!("  {ip}: NLST (no args) failed: {e}")),
    }

    log(&format!("  {ip}: all listing strategies failed"));
    Vec::new()
}

/// Fetch a directory listing for a specific path.
fn fetch_listing(ftp: &mut FtpStream, path: &str) -> Vec<String> {
    // Try LIST with path first, then CWD + LIST
    if let Ok(lines) = ftp.list(Some(path))
        && !lines.is_empty()
    {
        return lines;
    }
    if ftp.cwd(path).is_ok() {
        return ftp.list(None).unwrap_or_default();
    }
    Vec::new()
}

/// List files on an FTP host recursively up to `depth`.
///
/// Returns a list of paths relative to root. Depth 0 means root only.
///
/// # Errors
/// Returns an error if the FTP connection or listing fails.
pub fn tree_host(
    ip: &str,
    depth: u32,
    config: &FtpConfig,
) -> Result<Vec<String>, Box<dyn std::error::Error + Send + Sync>> {
    let addr = resolve_addr(ip)?;
    let mut ftp = FtpStream::connect_timeout(addr, Duration::from_secs(config.timeout_secs))?;
    ftp.login(&config.username, &config.password)?;

    let mut files = Vec::new();
    list_recursive(&mut ftp, "/", ip, depth, 0, &mut files);

    let _ = ftp.quit();
    Ok(files)
}

/// List a single directory on an FTP host (non-recursive).
///
/// Returns `FileEntry` items with name and type information.
///
/// # Errors
/// Returns an error if the FTP connection or listing fails.
pub fn list_dir(
    ip: &str,
    path: &str,
    config: &FtpConfig,
) -> Result<Vec<FileEntry>, Box<dyn std::error::Error + Send + Sync>> {
    let addr = resolve_addr(ip)?;
    let mut ftp = FtpStream::connect_timeout(addr, Duration::from_secs(config.timeout_secs))?;
    ftp.login(&config.username, &config.password)?;

    let lines = fetch_listing(&mut ftp, path);
    let entries: Vec<FileEntry> = lines.iter().filter_map(|l| parse_list_entry(l)).collect();

    let _ = ftp.quit();
    Ok(entries)
}

/// Download a file from an FTP host, preserving the remote path structure.
///
/// Files are stored at `{base_dir}/{remote_path}` (with leading `/` stripped).
/// Skips files that already exist locally. Returns the local path.
///
/// # Errors
/// Returns an error if the connection, retrieval, or write fails.
pub fn download_file(
    ip: &str,
    remote_path: &str,
    base_dir: &str,
    config: &FtpConfig,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let rel_path = remote_path.trim_start_matches('/');
    let local_path = format!("{base_dir}/{rel_path}");

    // Skip already downloaded files
    if std::path::Path::new(&local_path).exists() {
        return Ok(local_path);
    }

    // Ensure parent directories exist
    if let Some(parent) = std::path::Path::new(&local_path).parent() {
        std::fs::create_dir_all(parent)?;
    }

    let addr = resolve_addr(ip)?;
    let mut ftp = FtpStream::connect_timeout(addr, Duration::from_secs(config.timeout_secs))?;
    ftp.login(&config.username, &config.password)?;
    ftp.transfer_type(suppaftp::types::FileType::Binary)?;

    stream_to_file(&mut ftp, remote_path, Path::new(&local_path))?;
    fix_permissions(&local_path);

    let _ = ftp.quit();
    Ok(local_path)
}

/// Download multiple files and directories using a single FTP connection.
///
/// Files are streamed to disk; directories are cloned recursively.
/// Returns `(ok_count, fail_count)`.
///
/// # Errors
/// Returns an error if the FTP connection fails. Individual item failures
/// are counted in `fail_count` rather than aborting the batch.
pub fn download_batch(
    ip: &str,
    base_dir: &str,
    items: &[(FileEntry, String)],
    config: &FtpConfig,
) -> Result<(u64, u64), Box<dyn std::error::Error + Send + Sync>> {
    let addr = resolve_addr(ip)?;
    let mut ftp = FtpStream::connect_timeout(addr, Duration::from_secs(config.timeout_secs))?;
    ftp.login(&config.username, &config.password)?;
    ftp.transfer_type(suppaftp::types::FileType::Binary)?;

    std::fs::create_dir_all(base_dir)?;
    let mut ok: u64 = 0;
    let mut fail: u64 = 0;

    for (entry, remote_path) in items {
        if entry.is_dir {
            let rel = remote_path.trim_start_matches('/');
            let local_dir = Path::new(base_dir).join(rel);
            if std::fs::create_dir_all(&local_dir).is_err() {
                fail += 1;
                continue;
            }
            match crate::clone::clone_recursive(&mut ftp, remote_path, &local_dir) {
                Ok(count) => ok += count,
                Err(_) => fail += 1,
            }
        } else {
            let rel = remote_path.trim_start_matches('/');
            let local_path = Path::new(base_dir).join(rel);
            if local_path.exists() {
                ok += 1;
                continue;
            }
            match stream_to_file(&mut ftp, remote_path, &local_path) {
                Ok(()) => ok += 1,
                Err(_) => fail += 1,
            }
        }
    }

    let _ = ftp.quit();
    fix_permissions_recursive(base_dir);
    Ok((ok, fail))
}

fn list_recursive(
    ftp: &mut FtpStream,
    path: &str,
    ip: &str,
    max_depth: u32,
    current_depth: u32,
    files: &mut Vec<String>,
) {
    let lines = if path == "/" {
        fetch_root_listing(ftp, ip)
    } else {
        fetch_listing(ftp, path)
    };

    log(&format!("  {ip}: {path}: {} lines", lines.len()));

    for line in lines {
        let Some(entry) = parse_list_entry(&line) else {
            continue;
        };

        let full_path = if path == "/" {
            format!("/{}", entry.name)
        } else {
            format!("{path}/{}", entry.name)
        };

        files.push(full_path.clone());

        if entry.is_dir && current_depth < max_depth {
            list_recursive(ftp, &full_path, ip, max_depth, current_depth + 1, files);
        }
    }
}

/// Async version for use in the TUI and scan pipeline.
///
/// # Errors
/// Returns an error if the FTP connection or listing fails.
pub async fn tree_host_async(
    ip: String,
    depth: u32,
    config: &FtpConfig,
) -> Result<Vec<String>, Box<dyn std::error::Error + Send + Sync>> {
    let timeout = config.timeout_secs;
    let username = config.username.clone();
    let password = config.password.clone();

    tokio::task::spawn_blocking(move || {
        let start = std::time::Instant::now();
        log(&format!("{ip}: connecting (timeout={timeout}s)..."));
        let addr = resolve_addr(&ip)?;

        let phase = std::time::Instant::now();
        let mut ftp = match FtpStream::connect_timeout(addr, Duration::from_secs(timeout)) {
            Ok(ftp) => {
                log(&format!("{ip}: connected in {}ms", phase.elapsed().as_millis()));
                // Set read timeout so LIST/NLST don't hang on slow data connections
                let _ = ftp
                    .get_ref()
                    .set_read_timeout(Some(Duration::from_secs(timeout)));
                ftp
            }
            Err(e) => {
                log(&format!(
                    "{ip}: connect failed in {}ms: {e}",
                    phase.elapsed().as_millis()
                ));
                return Err(e.into());
            }
        };
        let connect_ms = phase.elapsed().as_millis();

        let phase = std::time::Instant::now();
        match ftp.login(&username, &password) {
            Ok(()) => log(&format!("{ip}: login OK in {}ms", phase.elapsed().as_millis())),
            Err(e) => {
                log(&format!(
                    "{ip}: login failed in {}ms: {e}",
                    phase.elapsed().as_millis()
                ));
                return Err(e.into());
            }
        }
        let login_ms = phase.elapsed().as_millis();

        let phase = std::time::Instant::now();
        let mut files = Vec::new();
        list_recursive(&mut ftp, "/", &ip, depth, 0, &mut files);
        let list_ms = phase.elapsed().as_millis();

        log(&format!(
            "{ip}: done in {}ms (connect {connect_ms}ms, login {login_ms}ms, list {list_ms}ms), {} files",
            start.elapsed().as_millis(),
            files.len()
        ));
        if !files.is_empty() {
            let preview: Vec<&str> = files.iter().take(5).map(String::as_str).collect();
            log(&format!("{ip}: files: {preview:?}"));
        }

        let _ = ftp.quit();
        Ok(files)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_addr_ipv4() {
        let addr = resolve_addr("127.0.0.1").unwrap();
        assert_eq!(addr.port(), 21);
        assert!(addr.is_ipv4());
    }

    #[test]
    fn resolve_addr_ipv4_standard() {
        let addr = resolve_addr("192.168.1.1").unwrap();
        assert_eq!(addr.port(), 21);
        assert_eq!(addr.ip().to_string(), "192.168.1.1");
    }

    #[test]
    fn resolve_addr_localhost() {
        let addr = resolve_addr("localhost").unwrap();
        assert_eq!(addr.port(), 21);
    }

    #[test]
    fn resolve_addr_invalid() {
        let result = resolve_addr("not.a.valid.host.example.invalid");
        assert!(result.is_err());
    }

    #[test]
    fn parse_list_unix_directory() {
        let line = "drwxr-xr-x    2 ftp      ftp          4096 Jan 01 12:00 pub";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "pub");
        assert!(entry.is_dir);
    }

    #[test]
    fn parse_list_unix_file() {
        let line = "-rw-r--r--    1 ftp      ftp        123456 Jan 01 12:00 readme.txt";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "readme.txt");
        assert!(!entry.is_dir);
    }

    #[test]
    fn parse_list_unix_spaces_in_name() {
        let line =
            "drwxr-xr-x    2 ftp      ftp          4096 Jan 01 12:00 System Volume Information";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "System Volume Information");
        assert!(entry.is_dir);
    }

    #[test]
    fn parse_list_unix_symlink() {
        let line = "lrwxrwxrwx    1 ftp      ftp             7 Jan 01 12:00 link -> target";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "link");
        assert!(!entry.is_dir);
    }

    #[test]
    fn parse_list_dot_entries() {
        assert!(parse_list_entry("drwxr-xr-x    2 ftp ftp 4096 Jan 01 12:00 .").is_none());
        assert!(parse_list_entry("drwxr-xr-x    2 ftp ftp 4096 Jan 01 12:00 ..").is_none());
    }

    #[test]
    fn parse_list_total_line() {
        assert!(parse_list_entry("total 42").is_none());
    }

    #[test]
    fn parse_list_empty() {
        assert!(parse_list_entry("").is_none());
        assert!(parse_list_entry("   ").is_none());
    }

    #[test]
    fn parse_list_raw_filename_fallback() {
        let entry = parse_list_entry("volume(sda1)").unwrap();
        assert_eq!(entry.name, "volume(sda1)");
        assert!(entry.is_dir); // unknown type defaults to dir
    }

    #[test]
    fn parse_list_raw_dot_filtered() {
        assert!(parse_list_entry(".").is_none());
        assert!(parse_list_entry("..").is_none());
    }

    #[test]
    fn parse_list_nlst_with_dotslash() {
        let entry = parse_list_entry("./some_file").unwrap();
        assert_eq!(entry.name, "some_file");
    }

    #[test]
    fn parse_list_entry_extracts_name() {
        let line = "drwxr-xr-x    2 ftp      ftp          4096 Jan 01 12:00 pub";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "pub");
        assert!(entry.is_dir);
    }

    #[test]
    fn parse_list_windows_dir() {
        let line = "01-05-26  03:32PM       <DIR>          pub";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "pub");
        assert!(entry.is_dir);
    }

    #[test]
    fn parse_list_windows_file() {
        let line = "12-29-25  07:04PM              3526945 info.zip";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "info.zip");
        assert!(!entry.is_dir);
    }

    #[test]
    fn parse_list_windows_dir_with_spaces() {
        let line = "11-20-17  10:56AM       <DIR>          Program Files";
        let entry = parse_list_entry(line).unwrap();
        assert_eq!(entry.name, "Program Files");
        assert!(entry.is_dir);
    }

    #[test]
    fn parse_list_windows_dot_filtered() {
        assert!(parse_list_entry("01-05-26  03:32PM       <DIR>          .").is_none());
        assert!(parse_list_entry("01-05-26  03:32PM       <DIR>          ..").is_none());
    }

    #[test]
    fn parse_list_rejects_path_traversal_unix() {
        assert!(parse_list_entry("drwxr-xr-x    2 ftp ftp 4096 Jan 01 12:00 ../../etc").is_none());
        assert!(
            parse_list_entry("-rw-r--r--    1 ftp ftp 100 Jan 01 12:00 ../secret.txt").is_none()
        );
    }

    #[test]
    fn parse_list_rejects_path_traversal_windows() {
        assert!(parse_list_entry("01-05-26  03:32PM       <DIR>          ../..").is_none());
        assert!(parse_list_entry("12-29-25  07:04PM              100 ../../etc/passwd").is_none());
    }

    #[test]
    fn parse_list_rejects_path_traversal_raw() {
        assert!(parse_list_entry("../../../etc/shadow").is_none());
        assert!(parse_list_entry("/etc/passwd").is_none());
    }

    #[test]
    fn parse_list_rejects_absolute_path_unix() {
        assert!(
            parse_list_entry("drwxr-xr-x    2 ftp ftp 4096 Jan 01 12:00 /etc/shadow").is_none()
        );
    }
}
