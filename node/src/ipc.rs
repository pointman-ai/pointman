//! The node's local socket, as the rest of the node reaches it (MB-359; Windows nodes, MB-358). On Unix these are
//! tokio's and std's Unix sockets, re-exported under their own names, so a call site only changes its `use`. On
//! Windows the local socket isn't there yet: connecting and binding say so, and the types can't be made. MB-360 puts a
//! named pipe behind the same names.

#[cfg(unix)]
pub use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
#[cfg(unix)]
pub use tokio::net::{UnixListener, UnixStream};

/// std's blocking Unix sockets, for the CLI.
pub mod blocking {
    #[cfg(unix)]
    pub use std::os::unix::net::{UnixListener, UnixStream};
    #[cfg(windows)]
    pub use super::windows::blocking::{UnixListener, UnixStream};
}

#[cfg(windows)]
pub use windows::{OwnedReadHalf, OwnedWriteHalf, UnixListener, UnixStream};

#[cfg(windows)]
mod windows {
    use std::io;
    use std::path::Path;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

    use crate::compat::not_yet;

    /// No value of it: a socket that can't be opened.
    #[derive(Debug)]
    enum Never {}

    fn refused(path: &Path) -> io::Error {
        not_yet(&format!("the node's local socket ({})", path.display()))
    }

    /// A peer's credentials, as tokio's `UCred`.
    pub struct UCred(Never);
    impl UCred {
        pub fn pid(&self) -> Option<i32> {
            match self.0 {}
        }
    }

    #[derive(Debug)]
    pub struct UnixStream(Never);
    impl UnixStream {
        pub async fn connect(path: impl AsRef<Path>) -> io::Result<UnixStream> {
            Err(refused(path.as_ref()))
        }
        pub fn into_split(self) -> (OwnedReadHalf, OwnedWriteHalf) {
            match self.0 {}
        }
        pub fn peer_cred(&self) -> io::Result<UCred> {
            match self.0 {}
        }
    }

    #[derive(Debug)]
    pub struct UnixListener(Never);
    impl UnixListener {
        pub fn bind(path: impl AsRef<Path>) -> io::Result<UnixListener> {
            Err(refused(path.as_ref()))
        }
        pub async fn accept(&self) -> io::Result<(UnixStream, ())> {
            match self.0 {}
        }
    }

    #[derive(Debug)]
    pub struct OwnedReadHalf(Never);
    #[derive(Debug)]
    pub struct OwnedWriteHalf(Never);

    impl AsyncRead for OwnedReadHalf {
        fn poll_read(self: Pin<&mut Self>, _: &mut Context<'_>, _: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
            match self.0 {}
        }
    }
    impl AsyncWrite for OwnedWriteHalf {
        fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, _: &[u8]) -> Poll<io::Result<usize>> {
            match self.0 {}
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            match self.0 {}
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            match self.0 {}
        }
    }

    pub mod blocking {
        use std::io::{self, Read, Write};
        use std::path::Path;
        use std::time::Duration;

        use super::{refused, Never};

        #[derive(Debug)]
        pub struct UnixStream(Never);
        impl UnixStream {
            pub fn connect(path: impl AsRef<Path>) -> io::Result<UnixStream> {
                Err(refused(path.as_ref()))
            }
            pub fn try_clone(&self) -> io::Result<UnixStream> {
                match self.0 {}
            }
            pub fn set_read_timeout(&self, _: Option<Duration>) -> io::Result<()> {
                match self.0 {}
            }
            pub fn set_write_timeout(&self, _: Option<Duration>) -> io::Result<()> {
                match self.0 {}
            }
        }
        impl Read for UnixStream {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                match self.0 {}
            }
        }
        impl Read for &UnixStream {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                match self.0 {}
            }
        }
        impl Write for UnixStream {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                match self.0 {}
            }
            fn flush(&mut self) -> io::Result<()> {
                match self.0 {}
            }
        }
        impl Write for &UnixStream {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                match self.0 {}
            }
            fn flush(&mut self) -> io::Result<()> {
                match self.0 {}
            }
        }

        #[derive(Debug)]
        pub struct UnixListener(Never);
        impl UnixListener {
            pub fn bind(path: impl AsRef<Path>) -> io::Result<UnixListener> {
                Err(refused(path.as_ref()))
            }
            pub fn accept(&self) -> io::Result<(UnixStream, ())> {
                match self.0 {}
            }
        }
    }
}
