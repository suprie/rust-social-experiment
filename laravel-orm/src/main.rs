mod api;
mod auth;
mod models;
mod store;

use std::process::ExitCode;

use laravel::Application;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("fixture-hash") => {
            println!("{}", auth::fixture_hash());
            return ExitCode::SUCCESS;
        }
        Some("fixture-token") => {
            let key = auth::key_from_env();
            let id = args.next().expect("fixture-token requires a user ID");
            println!(
                "{}",
                auth::sign(models::parse_id(&id).expect("invalid user ID"), &key)
            );
            return ExitCode::SUCCESS;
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
                    auth::sign(models::parse_id(&id).expect("invalid user ID"), &key)
                )
                .expect("could not write token");
            }
            return ExitCode::SUCCESS;
        }
        _ => {}
    }

    let settings = api::Settings::from_env();
    let diagnostics = settings.diagnostics();
    Application::configure()
        .with_routing(move |routing, _| {
            routing
                .api_prefix("/v1")
                .api(move |route| api::routes(route, settings));
        })
        .booted(async move |_| {
            if diagnostics {
                store::install_diagnostics();
            }
        })
        .run()
}
