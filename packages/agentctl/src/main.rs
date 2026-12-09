use agentctl::core::commands;
use agentctl::core::error::Error;
use agentctl::infrastructure::RealPorts;
use agentctl::presentation::{cli, output};

fn report(error: &Error, json: bool) -> ! {
    if json {
        println!("{}", serde_json::json!({ "error": error }));
    } else {
        eprintln!("agentctl: {}", error.message);
    }
    std::process::exit(1);
}

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // 引数を読めないときも `--json` なら JSON で返せるよう、先に調べておく。`--` より後ろは、ほかのコマンドに渡す引数
    let wants_json = args.iter().take_while(|arg| *arg != "--").any(|arg| arg == "--json");
    let cli = cli::parse(args).unwrap_or_else(|error| report(&error, wants_json));
    let ports = RealPorts::from_env().unwrap_or_else(|error| report(&error, cli.json));
    match commands::run(&ports.ctx(), cli.command.into()) {
        Ok(result) => match output::render(&result, cli.json) {
            Ok(text) => print!("{text}"),
            Err(error) => report(&error, cli.json),
        },
        Err(error) => report(&error, cli.json),
    }
}
