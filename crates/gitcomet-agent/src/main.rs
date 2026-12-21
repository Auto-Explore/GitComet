//! One repository per process. stdout is reserved for framed replies.
use gitcomet_core::agent::{
    Hello, Mode, Open, PROTOCOL, read_frame, read_handshake, write_handshake, write_reply,
};
use gitcomet_git_gix::{AgentReader, GixBackend};
use std::{io, sync::Arc};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args != [PROTOCOL] {
        return Err("invalid protocol".into());
    }
    write_handshake(&mut io::stdout(), &Hello::current())?;
    let Open { mode, root } = read_handshake(&mut io::stdin())?;
    if !root.is_absolute() {
        return Err("invalid repository".into());
    }
    let repo = AgentReader::open(&root)?;
    write_handshake(&mut io::stdout(), &true)?;
    match mode {
        Mode::Watch => gitcomet_state::store::agent_watch::serve(Arc::new(GixBackend), root)?,
        Mode::Read => {
            let mut input = io::stdin().lock();
            let mut output = io::stdout().lock();
            while let Ok(request) = read_frame(&mut input) {
                write_reply(&mut output, &repo.execute(request))?;
            }
        }
    }
    Ok(())
}
