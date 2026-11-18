//! `pointman attach` on Windows (MB-359; Windows nodes, MB-358): it takes your terminal raw (termios) and talks to
//! the app over a Unix socket, so it isn't there yet. The same arguments as attach.rs's, so `--help` reads the same.

use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::Args;

#[derive(Args)]
#[command(
    after_help = "The Pointman app runs this in your terminal app, when Settings › Terminals › Open terminals in \
                        names one: there's nothing to type. In it, Ctrl-] then . closes the terminal, Ctrl-] then k \
                        takes a session's keys (or gives them back), and Ctrl-] twice types one."
)]
pub struct AttachArgs {
    /// The app's socket for this terminal (it goes once attach connects)
    #[arg(long, value_name = "PATH", required_unless_present = "port", conflicts_with = "port")]
    pub socket: Option<PathBuf>,
    /// The app's port on 127.0.0.1, where it can't offer a socket; the ticket is in $POINTMAN_ATTACH_TICKET
    #[arg(long)]
    pub port: Option<u16>,
}

pub fn run(_a: AttachArgs) -> Result<()> {
    bail!("pointman attach: {}", crate::compat::not_yet("terminals"))
}
