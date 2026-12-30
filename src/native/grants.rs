// Included in a standalone, single-entry program.
static GRANTS: std::sync::OnceLock<Grants> = std::sync::OnceLock::new();
fn grants() -> &'static Grants {
    GRANTS.get().expect("entry configured host")
}

fn configure() {
    fn usage() -> ! {
        eprintln!("Usage: <program> [--allow-read <path>]... [--allow-create <path>] [--allow-list <path>] [--allow-env <name>] [--allow-clock] [--allow-http <url> | --mock-network <response>] [--allow-native <adapter>] [-- <arguments>...]");
        std::process::exit(2)
    }
    fn value(arg: Option<std::ffi::OsString>) -> String {
        arg.and_then(|s| s.into_string().ok())
            .filter(|s| !s.is_empty() && !s.starts_with('-'))
            .unwrap_or_else(|| usage())
    }
    let mut grants = Grants::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(key) = args.next() {
        let slot = match key.to_str() {
            Some("--") => {
                grants.arguments = args.map(|arg|arg.into_string().unwrap_or_else(|_|usage())).collect();
                if !grants.valid_arguments() {usage();}
                break;
            }
            Some("--allow-clock") if !grants.allow_clock => {
                grants.allow_clock=true;
                continue;
            }
            Some("--allow-env") => &mut grants.allow_env,
            Some("--allow-list") => &mut grants.allow_list,
            Some("--allow-read") => {
                if !grants.allow_read.insert(value(args.next())) {
                    usage();
                }
                continue;
            }
            Some("--allow-create") => &mut grants.allow_create,
            Some("--allow-native") => &mut grants.allow_native,
            Some("--allow-http") => &mut grants.allow_http,
            Some("--mock-network") => &mut grants.mock_network,
            _ => usage(),
        };
        if slot.replace(value(args.next())).is_some() {
            usage()
        }
    }
    if !grants.valid_network() {usage();}
    GRANTS.set(grants).unwrap();
}
