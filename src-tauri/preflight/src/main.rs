use ait_sdk_host::webview2::Version;
use ait_toolbox_preflight::diagnose;
use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let minimum = match args.as_slice() {
        [] => None,
        [flag] if flag == "--help" => {
            println!("Usage: ait-toolbox-preflight [--minimum four-part-version]");
            return ExitCode::SUCCESS;
        }
        [flag, raw] if flag == "--minimum" => match raw.parse::<Version>() {
            Ok(version) => Some(version),
            Err(_) => {
                eprintln!("Use a four-part numeric runtime version.");
                return ExitCode::from(64);
            }
        },
        _ => {
            eprintln!("Use --help for the supported arguments.");
            return ExitCode::from(64);
        }
    };
    let (code, report) = diagnose(minimum);
    println!("{report}");
    ExitCode::from(code)
}
