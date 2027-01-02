use super::{Hello, Mode, Open, PROTOCOL, Session, read_handshake, write_handshake};
use crate::wsl::{self, WslLocation};
use std::io::{self, Read, Write};
use std::process::{ChildStdin, ChildStdout, Command};

#[cfg(bundled_wsl_agent)]
const IMAGE: Option<(&[u8], &str)> = Some((
    include_bytes!(concat!(env!("OUT_DIR"), "/wsl-agent")),
    include_str!(concat!(env!("OUT_DIR"), "/wsl-agent.sha256")),
));
#[cfg(not(bundled_wsl_agent))]
const IMAGE: Option<(&[u8], &str)> = None;

pub fn bundled() -> bool {
    IMAGE.is_some()
}

pub struct Launcher {
    command: Command,
    image: &'static [u8],
    open: Open,
}

pub struct Connection {
    input: ChildStdout,
    output: ChildStdin,
    image: &'static [u8],
    open: Open,
}

/// No subprocess or file access here. The store also uses this to check
/// availability before creating a monitor thread.
pub fn wsl_launcher(location: &WslLocation, mode: Mode) -> Option<Launcher> {
    let (image, digest) = IMAGE?;
    if wsl::git_program(location) != "git" {
        return None;
    }
    let mut command = wsl::wsl_command(&location.distro, "/usr/bin/python3");
    command
        .args([
            "-I",
            "-S",
            "-B",
            "-c",
            include_str!("launch.py"),
            std::env::consts::ARCH,
        ])
        .arg(image.len().to_string())
        .arg(digest)
        .arg(PROTOCOL);
    // As for routed Git: a `GIT_DIR` left in the user's `WSLENV` must not
    // reach the agent or the Git it starts.
    let inherited = std::env::var("WSLENV").ok();
    command.env("WSLENV", wsl::wslenv([], &[], inherited.as_deref()));
    Some(Launcher {
        command,
        image,
        open: Open {
            root: location.linux_path.clone().into(),
            mode,
        },
    })
}

impl Launcher {
    pub fn spawn(self) -> io::Result<(Session, Connection)> {
        let mut session = Session::spawn(self.command)?;
        let connection = Connection {
            input: session.0.stdout.take().expect("piped stdout"),
            output: session.0.stdin.take().expect("piped stdin"),
            image: self.image,
            open: self.open,
        };
        Ok((session, connection))
    }
}

impl Connection {
    /// Called only on the pipe worker. The calling thread owns the child
    /// and can cancel even if the transfer or greeting is blocked.
    pub fn connect(mut self) -> io::Result<(ChildStdout, ChildStdin)> {
        let mut ready = [0; 4];
        self.input.read_exact(&mut ready)?;
        if &ready != b"GC1\n" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.output.write_all(self.image)?;
        self.output.flush()?;
        let hello: Hello = read_handshake(&mut self.input)?;
        if !hello.supports(&self.open.mode) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        write_handshake(&mut self.output, &self.open)?;
        if !read_handshake::<bool>(&mut self.input)? {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok((self.input, self.output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_and_capabilities_are_checked_before_opening() {
        let mut hello = Hello::current();
        hello.minor += 1;
        assert!(hello.supports(&Mode::Read));
        hello.capabilities.retain(|c| c != "stats");
        assert!(!hello.supports(&Mode::Read));
        assert!(hello.supports(&Mode::Watch));
        hello.build.push_str("-other");
        assert!(!hello.supports(&Mode::Watch));
        hello = Hello::current();
        hello.arch = "unknown".into();
        assert!(!hello.supports(&Mode::Read));
        hello = Hello::current();
        hello.protocol = "old".into();
        assert!(!hello.supports(&Mode::Watch));
    }
}
