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
pub fn not_yet(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what}: not on Windows yet"))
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
    pub use std::os::unix::fs::{symlink, FileExt, PermissionsExt};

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

/// Whether a process with this id is running (`kill(pid, 0)`, which a process of another user's answers with EPERM).
pub fn alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 only checks the process is there
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
            || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, STILL_ACTIVE};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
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

/// This computer's name, whole (gethostname). Windows: COMPUTERNAME.
pub fn hostname() -> Option<String> {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer is valid for its whole length; gethostname writes at most that much.
        if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..end]).into_owned())
    }
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME").ok()
    }
}

/// Bytes free to this user on the volume `dir` is on (statvfs's f_bavail × f_frsize). Windows: GetDiskFreeSpaceExW.
pub fn free_bytes(dir: &Path) -> io::Result<u64> {
    #[cfg(unix)]
    {
        let c = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a path with a NUL in it"))?;
        // SAFETY: a NUL-terminated path and a statvfs to fill
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // f_bavail and f_frsize are u32 on macOS and u64 on Linux
        #[allow(clippy::unnecessary_cast)]
        Ok(s.f_bavail as u64 * s.f_frsize as u64)
    }
    #[cfg(windows)]
    {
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
}

/// The node's own parent process (`std::os::unix::process::parent_id`). Windows: not yet, so None.
pub fn parent_id() -> Option<u32> {
    #[cfg(unix)]
    {
        Some(std::os::unix::process::parent_id())
    }
    #[cfg(windows)]
    {
        None
    }
}
