//! Writes the two chimes as engage.wav and disengage.wav, to listen to them:
//! `cargo run -p dash-core --example chime_wav -- DIR`

use std::path::PathBuf;

use dash_core::chime::{Chime, wav};

fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&dir)?;
    for (name, chime) in [("engage", Chime::Engage), ("disengage", Chime::Disengage)] {
        let path = dir.join(format!("{name}.wav"));
        std::fs::write(&path, wav(chime))?;
        println!("{}", path.display());
    }
    Ok(())
}
