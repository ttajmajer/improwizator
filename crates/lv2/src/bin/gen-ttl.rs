//! Writes `manifest.ttl` and `improwizator.ttl` into the directory given as the only argument.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(dir), None) = (args.next(), args.next()) else {
        eprintln!("usage: gen-ttl <bundle-dir>");
        return ExitCode::from(2);
    };
    let dir = Path::new(&dir);
    let write = |name: &str, text: String| std::fs::write(dir.join(name), text);
    let result = std::fs::create_dir_all(dir)
        .and_then(|()| write("manifest.ttl", impro_lv2::ttl::manifest_ttl()))
        .and_then(|()| {
            write(
                impro_lv2::ttl::PLUGIN_TTL_NAME,
                impro_lv2::ttl::plugin_ttl(),
            )
        });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gen-ttl: {}: {e}", dir.display());
            ExitCode::FAILURE
        }
    }
}
