use anyhow::{Result, ensure};
fn main() {
    if let Err(e) = run() {
        eprintln!("althdc-hdc: {e}");
        std::process::exit(1);
    }
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 2 || (args.len() == 3 && args[2] == "--root"),
        "usage: althdc-hdc LOOPBACK_OR_NETBIRD_IP:PORT ROOT_OWNED_AUTHORIZED_PEM [--root]"
    );
    altdb::hdc::run(args[0].parse()?, &args[1], args.len() == 3)
}
