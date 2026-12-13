#![forbid(unsafe_code)]

mod analysis;
mod config;
mod discovery;
mod logging;
mod output;
mod runtime;

use std::env;
use std::process::ExitCode;

use config::Config;
use logging::Level;
use runtime::ProductionService;

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if matches!(arguments.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        config::print_help();
        return ExitCode::SUCCESS;
    }
    let check_only = arguments
        .first()
        .is_some_and(|flag| flag == "--check-config");
    let config = match Config::parse(&arguments[usize::from(check_only)..]) {
        Ok(config) => config,
        Err(error) => {
            logging::event(
                Level::Error,
                "tdx_monitor",
                "configuration_failed",
                format_args!("detail={error}"),
            );
            eprintln!("Run magic-market-monitor-server --help for required options.");
            return ExitCode::from(2);
        }
    };
    if check_only {
        logging::event(
            Level::Info,
            "tdx_monitor",
            "configuration_valid",
            format_args!(
                "instruments={} discovery=skipped polling=skipped",
                config.watchlist.len()
            ),
        );
        return ExitCode::SUCCESS;
    }
    let mut service = match ProductionService::new(config) {
        Ok(service) => service,
        Err(error) => {
            logging::event(
                Level::Error,
                "tdx_monitor",
                "startup_failed",
                format_args!("detail={error}"),
            );
            return ExitCode::from(1);
        }
    };
    match service.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            logging::event(
                Level::Error,
                "tdx_monitor",
                "service_stopped",
                format_args!("detail={error}"),
            );
            ExitCode::from(1)
        }
    }
}
