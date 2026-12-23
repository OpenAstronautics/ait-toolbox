//! Standalone test-only executable for the A05 native confirmation smoke.

use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
};

fn main() -> io::Result<()> {
    let exe = env::current_exe()?;
    let working_directory = env::current_dir()?;
    let directory = exe
        .parent()
        .ok_or_else(|| io::Error::other("fixture directory missing"))?;
    let marker = fs::read(directory.join("a05-toolbox-fixture-scope.txt"))?;
    if marker != b"AIT-TOOLBOX-A05-OWNED" || env::args_os().count() != 1 {
        return Err(io::Error::other("fixture scope or arguments differ"));
    }
    if fs::canonicalize(directory)? != fs::canonicalize(working_directory)? {
        return Err(io::Error::other("fixture working directory differs"));
    }
    let pid = std::process::id();
    let mut record = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(directory.join(format!("a05-toolbox-launch-{pid}.txt")))?;
    writeln!(record, "pid={pid}")?;
    writeln!(record, "arguments=0")?;
    writeln!(record, "workingDirectory=selectedExecutableParent")?;
    record.sync_all()
}
