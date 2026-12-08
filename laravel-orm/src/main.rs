mod api;
mod models;
mod store;

use std::process::ExitCode;

use rust_social_api::fixture;

use laravel::Application;

fn main() -> ExitCode {
    if let Some(status) = fixture::run(std::env::args().skip(1)) {
        return status;
    }

    let settings = api::Settings::from_env();
    let diagnostics = settings.diagnostics();
    Application::configure()
        .with_routing(move |routing, _| {
            routing
                .api_prefix(rust_social_api::routes::PREFIX)
                .api(move |route| api::routes(route, settings));
        })
        .booted(async move |_| {
            if diagnostics {
                store::install_diagnostics();
            }
        })
        .run()
}
