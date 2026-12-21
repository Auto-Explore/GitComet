use super::{Hello, Mode, Open, PROTOCOL, Session, read_handshake, write_handshake};
use crate::wsl::{self, WslLocation};
use std::io::{self, Read, Write};
use std::process::{ChildStdin, ChildStdout, Command};

#[cfg(bundled_wsl_agent)]
const IMAGE: Option<(&[u8], &str)> = Some((
    include_bytes!(env!("WSL_IMAGE_PATH")),
    env!("WSL_IMAGE_SHA256"),
));
#[cfg(not(bundled_wsl_agent))]
const IMAGE: Option<(&[u8], &str)> = None;

pub fn bundled() -> bool {
    IMAGE.is_some()
}

pub struct Launcher {
    distro: String,
    command: Command,
    image: Option<&'static [u8]>,
    open: Open,
}

pub struct Connection {
    distro: String,
    input: ChildStdout,
    output: ChildStdin,
    image: Option<&'static [u8]>,
    open: Open,
}

/// No subprocess or file access here. The store also uses this to check
/// availability before creating a monitor thread.
pub fn wsl_launcher(location: &WslLocation, mode: Mode) -> Option<Launcher> {
    let choice = std::env::var("GITCOMET_WSL_AGENT")
        .ok()
        .or_else(|| super::enabled(&location.distro).then(|| "bundled".to_owned()))?;
    if wsl::git_program(location) != "git" {
        return None;
    }
    let (mut command, image) = match choice.as_str() {
        "bundled" => {
            let (bytes, digest) = IMAGE?;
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
                .arg(bytes.len().to_string())
                .arg(digest);
            (command, Some(bytes))
        }
        path if path.starts_with('/') => (wsl::wsl_command(&location.distro, path), None),
        _ => return None,
    };
    command.arg(PROTOCOL);
    // As for routed Git: a `GIT_DIR` left in the user's `WSLENV` must not
    // reach the agent or the Git it starts.
    let inherited = std::env::var("WSLENV").ok();
    command.env("WSLENV", wsl::wslenv([], &[], inherited.as_deref()));
    Some(Launcher {
        distro: location.distro.clone(),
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
        super::preferences::record(&self.distro, "Starting");
        let mut session = Session::spawn(self.command)
            .inspect_err(|_| super::preferences::record(&self.distro, "Could not start WSL"))?;
        let connection = Connection {
            distro: self.distro,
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
        let result = self.handshake();
        super::preferences::record(
            &self.distro,
            if result.is_ok() {
                "Connected"
            } else {
                "Unavailable. Check Python 3, Linux execution policy and repository access."
            },
        );
        result?;
        Ok((self.input, self.output))
    }

    fn handshake(&mut self) -> io::Result<()> {
        if let Some(image) = self.image {
            let mut ready = [0; 4];
            self.input.read_exact(&mut ready)?;
            if &ready != b"GC1\n" {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.output.write_all(image)?;
            self.output.flush()?;
        }
        let hello: Hello = read_handshake(&mut self.input)?;
        if !hello.supports(&self.open.mode) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        write_handshake(&mut self.output, &self.open)?;
        if !read_handshake::<bool>(&mut self.input)? {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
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
