use std::num::NonZeroU32;
use std::process::ExitCode;

use rust_social_core::parse_id;

use crate::auth;

pub fn run(mut args: impl Iterator<Item = String>) -> Option<ExitCode> {
    match args.next().as_deref() {
        Some("fixture-hash") => {
            let hash = match args.next() {
                None => auth::fixture_hash(),
                Some(value) => {
                    let Ok(iterations) = value.parse::<NonZeroU32>() else {
                        eprintln!("fixture-hash requires a positive iteration count");
                        return Some(ExitCode::FAILURE);
                    };
                    auth::fixture_hash_with_iterations(iterations.get())
                }
            };
            println!("{hash}");
        }
        Some("fixture-token") => {
            let key = auth::key_from_env();
            let id = args.next().expect("fixture-token requires a user ID");
            println!(
                "{}",
                auth::sign(parse_id(&id).expect("invalid user ID"), &key)
            );
        }
        Some("fixture-tokens") => {
            let key = auth::key_from_env();
            use std::io::{self, BufRead, Write};
            let mut output = io::BufWriter::new(io::stdout().lock());
            for id in io::stdin().lock().lines() {
                let id = id.expect("could not read user ID");
                writeln!(
                    output,
                    "{}",
                    auth::sign(parse_id(&id).expect("invalid user ID"), &key)
                )
                .expect("could not write token");
            }
        }
        _ => return None,
    }
    Some(ExitCode::SUCCESS)
}
