use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

fn main() -> io::Result<()> {
    let root = PathBuf::from(env::var_os("FIXTURE_ROOT").unwrap());
    let args: Vec<_> = env::args().skip(1).collect();
    let mut log = OpenOptions::new()
        .append(true)
        .open(root.join("requests"))?;
    writeln!(log, "{}", args.join("\t"))?;
    let response = if args.last().unwrap().ends_with("/SHA256SUMS") {
        "SHA256SUMS"
    } else {
        "archive"
    };
    io::stdout().write_all(&fs::read(root.join(response))?)
}
