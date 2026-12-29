// Included in a standalone, single-entry program.
static GRANTS: std::sync::OnceLock<Grants> = std::sync::OnceLock::new();
fn grants() -> &'static Grants {
    GRANTS.get().expect("entry configured host")
}

fn configure() {
    fn usage() -> ! {
        eprintln!("Usage: <program> [--allow-read <path>] [--allow-create <path>] [--mock-network <response>]");
        std::process::exit(2)
    }
    let mut grants = Grants::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(key) = args.next() {
        let slot = match key.to_str() {
            Some("--allow-read") => &mut grants.allow_read,
            Some("--allow-create") => &mut grants.allow_create,
            Some("--mock-network") => &mut grants.mock_network,
            _ => usage(),
        };
        let Some(value) = args.next().and_then(|s| s.into_string().ok()) else {
            usage()
        };
        if value.is_empty() || value.starts_with('-') || slot.replace(value).is_some() {
            usage()
        }
    }
    GRANTS.set(grants).unwrap();
}
