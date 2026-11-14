//! Where terminals open (VEL-105 step 5b; the Mac app's TerminalApps.swift, P9, MB-346; docs/dev/panes.md, "Terminals:
//! built in, or your own"): in Pointman's own pane, or in the terminal app you already use, beside Pointman and linked
//! to it. The app opens the terminal as always and relays it to `pointman attach`, which the chosen app runs through a
//! login, interactive zsh, so your own PATH finds it. The key never goes on a command line: attach gets it over the
//! socket.
//!
//! Here: the places, their words, and how each starts attach. Which are installed on this Mac is the board's to say
//! (`Board::terminal_apps`), as macOS knows them by their bundle ids.

/// A place terminals open, in the Mac's order (Swift's `TerminalApp.allCases`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerminalApp {
    /// Pointman's own pane
    Pointman,
    Ghostty,
    Iterm2,
    Terminal,
    Wezterm,
    Kitty,
}

/// How an app starts attach: its own arguments (Ghostty, WezTerm, kitty: a new instance running the command), or a
/// `.command` file it opens (Terminal and iTerm2, which take no command at launch).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Arguments(Vec<String>),
    CommandFile(String),
}

impl TerminalApp {
    pub const ALL: [TerminalApp; 6] =
        [TerminalApp::Pointman, TerminalApp::Ghostty, TerminalApp::Iterm2, TerminalApp::Terminal, TerminalApp::Wezterm, TerminalApp::Kitty];

    /// Its word in the settings file (`[terminal] app`), the Mac's `terminalApp` value: "ghostty".
    pub fn id(self) -> &'static str {
        match self {
            TerminalApp::Pointman => "pointman",
            TerminalApp::Ghostty => "ghostty",
            TerminalApp::Iterm2 => "iterm2",
            TerminalApp::Terminal => "terminal",
            TerminalApp::Wezterm => "wezterm",
            TerminalApp::Kitty => "kitty",
        }
    }

    pub fn from_id(id: &str) -> Option<TerminalApp> {
        TerminalApp::ALL.into_iter().find(|a| a.id() == id)
    }

    /// Its name, as the Mac's picker says it.
    pub fn name(self) -> &'static str {
        match self {
            TerminalApp::Pointman => "Pointman",
            TerminalApp::Ghostty => "Ghostty",
            TerminalApp::Iterm2 => "iTerm2",
            TerminalApp::Terminal => "Terminal",
            TerminalApp::Wezterm => "WezTerm",
            TerminalApp::Kitty => "kitty",
        }
    }

    /// How macOS knows it; None: Pointman's own pane.
    pub fn bundle_id(self) -> Option<&'static str> {
        match self {
            TerminalApp::Pointman => None,
            TerminalApp::Ghostty => Some("com.mitchellh.ghostty"),
            TerminalApp::Iterm2 => Some("com.googlecode.iterm2"),
            TerminalApp::Terminal => Some("com.apple.Terminal"),
            TerminalApp::Wezterm => Some("com.github.wez.wezterm"),
            TerminalApp::Kitty => Some("net.kovidgoyal.kitty"),
        }
    }

    /// Where terminals open, given the settings file's word and what's installed: the one picked while it's still
    /// installed, else Pointman's own pane (Swift's `TerminalApp.chosen`).
    pub fn chosen(picked: &str, installed: &[TerminalApp]) -> TerminalApp {
        match TerminalApp::from_id(picked) {
            Some(a) if a == TerminalApp::Pointman || installed.contains(&a) => a,
            _ => TerminalApp::Pointman,
        }
    }

    /// The shell line attach runs: `pointman-node` from your own PATH, else `pointman`, else ~/.local/bin's, the
    /// socket quoted. Nothing secret is in it.
    pub fn attach_line(socket: &str) -> String {
        // the Rust node's binary has attach (c9495df); `pointman` hands on to it once it's the Rust CLI
        String::from(r#"exec "${commands[pointman-node]:-${commands[pointman]:-$HOME/.local/bin/pointman}}" attach --socket "#) + &quoted(socket)
    }

    /// How it starts attach on `socket`; None for Pointman's own pane.
    pub fn launch(self, socket: &str) -> Option<Launch> {
        let shell = vec!["/bin/zsh".to_string(), "-lic".to_string(), TerminalApp::attach_line(socket)];
        let with = |first: &[&str]| first.iter().map(|s| s.to_string()).chain(shell.iter().cloned()).collect::<Vec<_>>();
        match self {
            TerminalApp::Pointman => None,
            TerminalApp::Ghostty => Some(Launch::Arguments(with(&["-e"]))),
            TerminalApp::Wezterm => Some(Launch::Arguments(with(&["start", "--always-new-process", "--"]))),
            TerminalApp::Kitty => Some(Launch::Arguments(shell)),
            // the file removes itself as it starts, then becomes attach
            TerminalApp::Terminal | TerminalApp::Iterm2 => Some(Launch::CommandFile(format!(
                "#!/bin/zsh\nrm -f -- \"$0\"\n/bin/zsh -lic {}\n",
                quoted(&TerminalApp::attach_line(socket))
            ))),
        }
    }
}

/// A terminal opened from here in your own terminal app, as its pane shows it (the Mac app's placeholder: "Opening
/// Ghostty…", then the terminal's title and "In Ghostty ↗").
#[derive(Clone, Debug, PartialEq)]
pub struct Outside {
    pub app: TerminalApp,
    /// `pointman attach` there has connected and has the terminal
    pub linked: bool,
    /// it couldn't open there, and why; the terminal is closed
    pub failed: Option<String>,
}

/// `s` in single quotes for zsh, a quote in it closed, escaped and opened again.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_places_are_the_macs_in_its_order_and_words() {
        let names: Vec<&str> = TerminalApp::ALL.iter().map(|a| a.name()).collect();
        assert_eq!(names, ["Pointman", "Ghostty", "iTerm2", "Terminal", "WezTerm", "kitty"]);
        for a in TerminalApp::ALL {
            assert_eq!(TerminalApp::from_id(a.id()), Some(a), "{a:?}'s word reads back");
        }
        assert_eq!(TerminalApp::from_id("alacritty"), None);
        assert_eq!(TerminalApp::Pointman.bundle_id(), None);
        assert_eq!(TerminalApp::Ghostty.bundle_id(), Some("com.mitchellh.ghostty"));
        assert_eq!(TerminalApp::Terminal.bundle_id(), Some("com.apple.Terminal"));
    }

    #[test]
    fn the_one_picked_while_its_installed_else_pointmans_own_pane() {
        let here = [TerminalApp::Pointman, TerminalApp::Ghostty, TerminalApp::Terminal];
        assert_eq!(TerminalApp::chosen("ghostty", &here), TerminalApp::Ghostty);
        assert_eq!(TerminalApp::chosen("kitty", &here), TerminalApp::Pointman, "not installed (any more)");
        assert_eq!(TerminalApp::chosen("", &here), TerminalApp::Pointman, "none picked");
        assert_eq!(TerminalApp::chosen("nonsense", &here), TerminalApp::Pointman);
        assert_eq!(TerminalApp::chosen("pointman", &[]), TerminalApp::Pointman);
    }

    #[test]
    fn attach_runs_from_your_own_path_with_the_socket_quoted() {
        assert_eq!(
            TerminalApp::attach_line("/tmp/pm-1a2b/a"),
            r#"exec "${commands[pointman-node]:-${commands[pointman]:-$HOME/.local/bin/pointman}}" attach --socket '/tmp/pm-1a2b/a'"#
        );
        assert!(TerminalApp::attach_line("/tmp/it's/a").ends_with(r"--socket '/tmp/it'\''s/a'"), "a quote in the path stays a quote");
    }

    #[test]
    fn each_app_starts_attach_its_own_way() {
        let line = TerminalApp::attach_line("/s/a");
        assert_eq!(TerminalApp::Pointman.launch("/s/a"), None);
        assert_eq!(TerminalApp::Ghostty.launch("/s/a"), Some(Launch::Arguments(vec!["-e".into(), "/bin/zsh".into(), "-lic".into(), line.clone()])));
        assert_eq!(
            TerminalApp::Wezterm.launch("/s/a"),
            Some(Launch::Arguments(vec!["start".into(), "--always-new-process".into(), "--".into(), "/bin/zsh".into(), "-lic".into(), line.clone()]))
        );
        assert_eq!(TerminalApp::Kitty.launch("/s/a"), Some(Launch::Arguments(vec!["/bin/zsh".into(), "-lic".into(), line.clone()])));
        let Some(Launch::CommandFile(script)) = TerminalApp::Terminal.launch("/s/a") else { panic!("Terminal opens a .command") };
        assert_eq!(
            script,
            "#!/bin/zsh\nrm -f -- \"$0\"\n/bin/zsh -lic 'exec \"${commands[pointman-node]:-${commands[pointman]:-$HOME/.local/bin/pointman}}\" attach --socket '\\''/s/a'\\'''\n"
        );
        assert_eq!(TerminalApp::Iterm2.launch("/s/a"), TerminalApp::Terminal.launch("/s/a"), "iTerm2 too");
    }
}
