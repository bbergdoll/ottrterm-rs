//! Remote file operations over SFTP. Everything here must run on the tokio
//! runtime (see [`crate::ssh::on_tokio`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{Context as _, Result, bail};
use parking_lot::Mutex;
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CHUNK: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<u32>,
    pub permissions: Option<u32>,
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

pub fn parent(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => trimmed[..idx].to_string(),
    }
}

pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

pub async fn home(sftp: Arc<SftpSession>) -> Result<String> {
    Ok(sftp.canonicalize(".").await?)
}

pub async fn list_dir(sftp: Arc<SftpSession>, dir: String) -> Result<(String, Vec<RemoteEntry>)> {
    let dir = sftp
        .canonicalize(dir.clone())
        .await
        .with_context(|| format!("cannot open {dir}"))?;
    let mut entries = Vec::new();
    for entry in sftp.read_dir(dir.clone()).await? {
        let name = entry.file_name();
        if name == "." || name == ".." {
            continue;
        }
        let path = join(&dir, &name);
        let meta = entry.metadata();
        let is_link = meta.file_type().is_symlink();
        let mut is_dir = meta.is_dir();
        if is_link {
            // Follow the link so linked folders can be opened.
            if let Ok(target) = sftp.metadata(path.clone()).await {
                is_dir = target.is_dir();
            }
        }
        entries.push(RemoteEntry {
            name,
            path,
            is_dir,
            is_link,
            size: meta.size.unwrap_or(0),
            modified: meta.mtime,
            permissions: meta.permissions,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok((dir, entries))
}

/// Shared progress counters, polled by the UI while a transfer runs.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub current: Mutex<String>,
    pub cancelled: AtomicBool,
}

impl Progress {
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        Ok(())
    }
}

async fn remote_size(sftp: &SftpSession, path: &str, is_dir: bool) -> Result<u64> {
    if !is_dir {
        return Ok(sftp.metadata(path.to_string()).await?.size.unwrap_or(0));
    }
    let mut total = 0;
    let mut stack = vec![path.to_string()];
    while let Some(dir) = stack.pop() {
        for entry in sftp.read_dir(dir.clone()).await? {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let meta = entry.metadata();
            if meta.is_dir() {
                stack.push(join(&dir, &name));
            } else {
                total += meta.size.unwrap_or(0);
            }
        }
    }
    Ok(total)
}

pub async fn download(
    sftp: Arc<SftpSession>,
    remote: String,
    is_dir: bool,
    local: PathBuf,
    progress: Arc<Progress>,
) -> Result<()> {
    progress
        .total
        .fetch_add(remote_size(&sftp, &remote, is_dir).await?, Ordering::Relaxed);
    if !is_dir {
        return download_file(&sftp, &remote, &local, &progress).await;
    }
    let mut stack = vec![(remote, local)];
    while let Some((rdir, ldir)) = stack.pop() {
        tokio::fs::create_dir_all(&ldir).await?;
        for entry in sftp.read_dir(rdir.clone()).await? {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let rpath = join(&rdir, &name);
            let lpath = ldir.join(&name);
            if entry.metadata().is_dir() {
                stack.push((rpath, lpath));
            } else if !entry.metadata().file_type().is_symlink() {
                download_file(&sftp, &rpath, &lpath, &progress).await?;
            }
        }
    }
    Ok(())
}

async fn download_file(
    sftp: &SftpSession,
    remote: &str,
    local: &Path,
    progress: &Progress,
) -> Result<()> {
    *progress.current.lock() = remote.to_string();
    let mut src = sftp
        .open(remote.to_string())
        .await
        .with_context(|| format!("cannot open {remote}"))?;
    let mut dst = tokio::fs::File::create(local)
        .await
        .with_context(|| format!("cannot create {}", local.display()))?;
    let mut buf = vec![0u8; CHUNK];
    loop {
        progress.check()?;
        let n = src.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).await?;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    dst.flush().await?;
    Ok(())
}

pub async fn upload(
    sftp: Arc<SftpSession>,
    local: PathBuf,
    remote_dir: String,
    progress: Arc<Progress>,
) -> Result<()> {
    let name = local
        .file_name()
        .context("invalid local path")?
        .to_string_lossy()
        .to_string();
    let target = join(&remote_dir, &name);

    let mut files = Vec::new();
    let mut dirs = Vec::new();
    if local.is_dir() {
        let mut stack = vec![(local.clone(), target.clone())];
        while let Some((ldir, rdir)) = stack.pop() {
            dirs.push(rdir.clone());
            let mut read = tokio::fs::read_dir(&ldir).await?;
            while let Some(entry) = read.next_entry().await? {
                let rpath = join(&rdir, &entry.file_name().to_string_lossy());
                let ty = entry.file_type().await?;
                if ty.is_dir() {
                    stack.push((entry.path(), rpath));
                } else if ty.is_file() {
                    files.push((entry.path(), rpath, entry.metadata().await?.len()));
                }
            }
        }
    } else {
        let len = tokio::fs::metadata(&local).await?.len();
        files.push((local, target, len));
    }

    progress
        .total
        .fetch_add(files.iter().map(|f| f.2).sum(), Ordering::Relaxed);
    for dir in dirs {
        if !sftp.try_exists(dir.clone()).await.unwrap_or(false) {
            sftp.create_dir(dir.clone())
                .await
                .with_context(|| format!("cannot create {dir}"))?;
        }
    }
    for (lpath, rpath, _) in files {
        upload_file(&sftp, &lpath, &rpath, &progress).await?;
    }
    Ok(())
}

pub async fn upload_file(
    sftp: &SftpSession,
    local: &Path,
    remote: &str,
    progress: &Progress,
) -> Result<()> {
    *progress.current.lock() = local.display().to_string();
    let mut src = tokio::fs::File::open(local)
        .await
        .with_context(|| format!("cannot open {}", local.display()))?;
    let mut dst = sftp
        .open_with_flags(
            remote.to_string(),
            OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
        )
        .await
        .with_context(|| format!("cannot write {remote}"))?;
    let mut buf = vec![0u8; CHUNK];
    loop {
        progress.check()?;
        let n = src.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).await?;
        progress.done.fetch_add(n as u64, Ordering::Relaxed);
    }
    dst.shutdown().await?;
    Ok(())
}

pub async fn remove(sftp: Arc<SftpSession>, path: String, is_dir: bool) -> Result<()> {
    if !is_dir {
        return Ok(sftp.remove_file(path).await?);
    }
    // Depth-first: collect every directory, delete files on the way, then the
    // directories deepest first.
    let mut dirs = Vec::new();
    let mut stack = vec![path];
    while let Some(dir) = stack.pop() {
        for entry in sftp.read_dir(dir.clone()).await? {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let child = join(&dir, &name);
            let meta = entry.metadata();
            if meta.is_dir() && !meta.file_type().is_symlink() {
                stack.push(child);
            } else {
                sftp.remove_file(child).await?;
            }
        }
        dirs.push(dir);
    }
    for dir in dirs.into_iter().rev() {
        sftp.remove_dir(dir).await?;
    }
    Ok(())
}

pub async fn mkdir(sftp: Arc<SftpSession>, path: String) -> Result<()> {
    Ok(sftp.create_dir(path).await?)
}

pub async fn rename(sftp: Arc<SftpSession>, from: String, to: String) -> Result<()> {
    Ok(sftp.rename(from, to).await?)
}

pub fn format_size(size: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = size as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn format_permissions(mode: u32, is_dir: bool, is_link: bool) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_link {
        'l'
    } else if is_dir {
        'd'
    } else {
        '-'
    });
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    s
}

/// Formats a unix timestamp as `YYYY-MM-DD HH:MM` (UTC).
pub fn format_time(secs: u32) -> String {
    let secs = secs as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(join("/home/u", "a"), "/home/u/a");
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(parent("/home/u"), "/home");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(file_name("/home/u/file.txt"), "file.txt");
    }

    #[test]
    fn formatting() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_permissions(0o755, true, false), "drwxr-xr-x");
        assert_eq!(format_time(0), "1970-01-01 00:00");
        assert_eq!(format_time(1_700_000_000), "2023-11-14 22:13");
    }
}
