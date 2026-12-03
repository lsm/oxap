use std::error::Error;
use std::io;
use std::time::Duration;

use oxap_auth::{anthropic, codex, copilot, ProviderAuth};

#[path = "loopback/transport.rs"]
mod loopback;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    let [_, provider, port] = args.as_slice() else {
        return Err("usage: loopback_login <anthropic|codex|copilot> <stub-port>".into());
    };
    let transport = loopback::LoopbackTransport::new(port.parse()?)?;
    let show = |url: &str, message: &str| println!("{url}\n{message}");
    let credential = match provider.as_str() {
        "anthropic" => {
            let tokens = anthropic::login_pasted(&transport, |url| {
                println!("{url}");
                let mut code = String::new();
                io::stdin().read_line(&mut code).unwrap();
                code
            })?;
            (tokens.access, tokens.refresh)
        }
        provider => {
            let auth = match provider {
                "codex" => codex::login_device(&transport, show, &|| false, Duration::from_secs(5)),
                "copilot" => copilot::login_device(&transport, "", show, &|| false),
                _ => return Err("unknown fixture provider".into()),
            }?;
            let ProviderAuth::OAuth {
                access, refresh, ..
            } = auth
            else {
                return Err("expected an OAuth credential".into());
            };
            (access, refresh)
        }
    };
    if credential.0 != "stub-access" || credential.1 != "stub-refresh" {
        return Err("the login returned unexpected credentials".into());
    }
    println!("signed in: {provider}");
    Ok(())
}
