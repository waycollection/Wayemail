//! Wayemail: Gmail, natively.

mod once;
mod places;
mod settings;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--sync-once")
        && let Err(error) = once::run()
    {
        eprintln!("wayemail: {error}");
        std::process::exit(1);
    }
}
