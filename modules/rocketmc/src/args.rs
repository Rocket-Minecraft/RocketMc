//! Command line argument parsing.

pub fn has_init_settings_arg(mut args: impl Iterator<Item = String>) -> bool {
    args.any(|arg| arg == "--init-settings" || arg == "--initSettings")
}

pub fn parse_convert_world_arg(mut args: impl Iterator<Item = String>) -> Option<String> {
    while let Some(arg) = args.next() {
        if arg == "--convert-world" {
            return Some(args.next().unwrap_or_default());
        }
        if let Some(value) = arg.strip_prefix("--convert-world=") {
            return Some(value.to_string());
        }
    }
    None
}
