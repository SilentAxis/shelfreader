#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[cfg(feature = "desktop")]
mod desktop;
mod library;
mod narration;
mod server;
mod store;
#[cfg(test)]
mod tests;
mod text;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--serve") {
        tokio::runtime::Runtime::new()?.block_on(server::run())
    } else {
        #[cfg(feature = "desktop")]
        {
            desktop::run(args)
        }
        #[cfg(not(feature = "desktop"))]
        {
            tokio::runtime::Runtime::new()?.block_on(server::run())
        }
    }
}
