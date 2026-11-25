//! What differs between Unix and Windows, in one place (MB-359; Windows nodes, MB-358). On Unix each call is what the
//! node did before, moved here as it was; on Windows it does the same, or says "not on Windows yet".
//!
//! **File modes fail closed** (shipwright and boardsmith, thread 28977 [29106]): Windows has no modes, and the node's
//! secrets (tokens, agent.toml, the machine key, the vault) rely on 0600/0700. Until owner-only ACLs come (MB-361), a
//! mode that keeps the group and others out is refused on Windows, never skipped; one that lets them in needs nothing
//! there (it has no exec bit either). Reading a mode gives 0600, so code that keeps a file's mode keeps it private and
//! is refused too.

use std::io;
use std::path::Path;

/// What a Windows node can't do yet, as an error.
#[cfg(windows)]
pub fn not_yet(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what}: not on Windows yet"))
}

/// More open files for this process than launchd gives a Mac's program (256): every agent session, run log,
/// extension and call to core holds some, and a node at its limit can't look up core's name, start a program or
/// take a connection on its socket, and stops its extensions with their jobs (MB-961: mac-m4 with about 25 sessions,
/// 23 Nov). Its soft limit goes up to 10,240 (macOS's most for one process), or the hard limit if that's lower; what
/// it was and what it is now. Programs it starts get the same. Windows has no such limit.
pub fn more_open_files() -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: both calls only read and write the struct they're given
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
            return None;
        }
        let was = limit.rlim_cur;
        limit.rlim_cur = was.max(limit.rlim_max.min(10_240));
        // SAFETY: as above
        (unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } == 0).then_some((was as u64, limit.rlim_cur as u64))
    }
    #[cfg(windows)]
    {
        None
    }
}

/// `chmod`. Windows: an open mode (one the group or others have a bit of) needs nothing; a private one is refused.
pub fn set_mode(path: impl AsRef<Path>, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(windows)]
    {
        windows_mode(path.as_ref(), mode)
    }
}

/// `set_permissions` on an open file, as `set_mode`.
pub fn set_file_mode(file: &std::fs::File, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(mode))
    }
    #[cfg(windows)]
    {
        let _ = file;
        windows_mode(Path::new("a file"), mode)
    }
}

#[cfg(windows)]
fn windows_mode(path: &Path, mode: u32) -> io::Result<()> {
    if mode & 0o077 == 0 {
        Err(not_yet(&format!("making {} private (mode {mode:o})", path.display())))
    } else {
        Ok(())
    }
}

/// std's `std::os::unix::fs` traits and calls, under the same names on Windows. `OpenOptionsExt::mode` and
/// `DirBuilderExt::mode` have no stand-in: what makes a private file or folder is off on Windows until MB-361.
pub mod fs {
    #[cfg(unix)]
    pub use std::os::unix::fs::{symlink, FileExt, MetadataExt, PermissionsExt};

    /// A symlink. Windows: not yet (it needs Developer Mode or an admin there).
    #[cfg(windows)]
    pub fn symlink(_original: impl AsRef<std::path::Path>, link: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        Err(super::not_yet(&format!("linking {}", link.as_ref().display())))
    }

    /// `Permissions::mode`. Windows: always 0600, so a mode kept from a file stays private (and `set_mode` refuses it).
    #[cfg(windows)]
    pub trait PermissionsExt {
        fn mode(&self) -> u32;
    }
    #[cfg(windows)]
    impl PermissionsExt for std::fs::Permissions {
        fn mode(&self) -> u32 {
            if self.readonly() {
                0o400
            } else {
                0o600
            }
        }
    }

    /// `Metadata::ino`, for telling a file from another put in its place. Windows: its creation time (stable Rust
    /// has no file index there), which a file renamed over the old one doesn't share.
    #[cfg(windows)]
    pub trait MetadataExt {
        fn ino(&self) -> u64;
    }
    #[cfg(windows)]
    impl MetadataExt for std::fs::Metadata {
        fn ino(&self) -> u64 {
            std::os::windows::fs::MetadataExt::creation_time(self)
        }
    }

    /// Reads and writes at an offset, as pread/pwrite: `seek_read`/`seek_write` on Windows, which also move the
    /// file's cursor (none of the node's callers use it).
    #[cfg(windows)]
    pub trait FileExt {
        fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> std::io::Result<()>;
        fn write_all_at(&self, buf: &[u8], offset: u64) -> std::io::Result<()>;
    }
    #[cfg(windows)]
    impl FileExt for std::fs::File {
        fn read_exact_at(&self, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
            use std::os::windows::fs::FileExt;
            while !buf.is_empty() {
                match self.seek_read(buf, offset) {
                    Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                    Ok(n) => {
                        buf = &mut buf[n..];
                        offset += n as u64;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
        fn write_all_at(&self, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
            use std::os::windows::fs::FileExt;
            while !buf.is_empty() {
                match self.seek_write(buf, offset) {
                    Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
                    Ok(n) => {
                        buf = &buf[n..];
                        offset += n as u64;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
    }
}

/// Whether a process with this id is running (as `kill(pid, 0)` says, where one of another user's answers EPERM).
#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: the handle is checked, used once and closed
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // there, but not ours to ask about
            return io::Error::last_os_error().raw_os_error() == Some(ERROR_ACCESS_DENIED as i32);
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// Ends a process: SIGTERM, or SIGKILL when `hard`. Windows: `hard` ends it at once (TerminateProcess); asking it to
/// stop isn't there yet (MB-358's Job Objects).
pub fn end(pid: u32, hard: bool) -> io::Result<()> {
    if pid == 0 || pid > i32::MAX as u32 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(unix)]
    {
        // SAFETY: a signal to one process
        if unsafe { libc::kill(pid as libc::pid_t, if hard { libc::SIGKILL } else { libc::SIGTERM }) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        if !hard {
            return Err(not_yet("asking a process to stop"));
        }
        // SAFETY: a handle opened here, used once and closed here
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            let ok = TerminateProcess(h, 1) != 0;
            let e = io::Error::last_os_error();
            CloseHandle(h);
            if ok {
                Ok(())
            } else {
                Err(e)
            }
        }
    }
}

/// Bytes free to this user on the volume `dir` is on (statvfs's f_bavail × f_frsize, on Unix).
#[cfg(windows)]
pub fn free_bytes(dir: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    // SAFETY: a NUL-terminated wide path and a u64 to fill; the other outputs may be null
    if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(free)
}

#[cfg(all(test, unix))]
mod open_files {
    #[test]
    fn the_node_gives_itself_more_open_files_and_never_fewer() {
        let (was, now) = super::more_open_files().expect("the limit");
        assert!(now >= was && now >= 256, "{was} -> {now}");
        // again: nothing left to raise, and nothing lowered
        assert_eq!(super::more_open_files(), Some((now, now)));
    }
}
