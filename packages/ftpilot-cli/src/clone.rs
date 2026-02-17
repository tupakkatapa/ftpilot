use std::fs;
use std::path::Path;
use std::time::Duration;

use suppaftp::FtpStream;

use crate::FtpConfig;
use crate::ftp::{fix_permissions_recursive, parse_list_entry, resolve_addr, stream_to_file};

/// Clone (mirror) an FTP directory to a local path.
///
/// Skips files that already exist locally. Returns the number of new files downloaded.
///
/// # Errors
/// Returns an error if the FTP connection, listing, or file download fails.
pub fn clone_host(
    ip: &str,
    remote_path: &str,
    local_dir: &str,
    config: &FtpConfig,
) -> Result<u64, Box<dyn std::error::Error + Send + Sync>> {
    let addr = resolve_addr(ip)?;
    let mut ftp = FtpStream::connect_timeout(addr, Duration::from_secs(config.timeout_secs))?;
    ftp.login(&config.username, &config.password)?;
    ftp.transfer_type(suppaftp::types::FileType::Binary)?;

    let local = Path::new(local_dir);
    fs::create_dir_all(local)?;

    let count = clone_recursive(&mut ftp, remote_path, local)?;

    let _ = ftp.quit();
    fix_permissions_recursive(local_dir);
    Ok(count)
}

pub(crate) fn clone_recursive(
    ftp: &mut FtpStream,
    remote_path: &str,
    local_dir: &Path,
) -> Result<u64, Box<dyn std::error::Error + Send + Sync>> {
    let lines = match ftp.list(Some(remote_path)) {
        Ok(lines) => lines,
        Err(e) => {
            eprintln!("  list {remote_path}: {e}");
            return Ok(0);
        }
    };
    let mut count: u64 = 0;

    for line in lines {
        let Some(entry) = parse_list_entry(&line) else {
            continue;
        };

        let full_remote = if remote_path == "/" {
            format!("/{}", entry.name)
        } else {
            format!("{remote_path}/{}", entry.name)
        };
        let local_path = local_dir.join(&entry.name);

        if entry.is_dir {
            fs::create_dir_all(&local_path)?;
            count += clone_recursive(ftp, &full_remote, &local_path)?;
        } else if !local_path.exists() {
            match stream_to_file(ftp, &full_remote, &local_path) {
                Ok(()) => {
                    count += 1;
                    eprintln!("  {full_remote} -> {}", local_path.display());
                }
                Err(e) => {
                    eprintln!("  skip {full_remote}: {e}");
                }
            }
        }
    }

    Ok(count)
}
