//! Build-time input for a trusted, synthetic fixture. Includes payload
//! constraints and dictionary values. Treat the result as plan source.
use std::{
    env,
    io::{self, Write},
    path::Path,
};

fn main() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let Some(root) = args.next().filter(|_| args.next().is_none()) else {
        return Err("Expected one reviewed plan directory".into());
    };
    let bytes = opentp::portable::project(Path::new(&root))?;
    io::stdout()
        .lock()
        .write_all(&bytes)
        .map_err(|e| e.to_string())
}
