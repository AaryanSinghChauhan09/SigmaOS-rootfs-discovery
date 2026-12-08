#![forbid(unsafe_code)]
use rootfs_discovery::*;

fn main() {
    match live_root() {
        Some(r) => {
            println!("root: {} on {} ({})", r.target, r.source, r.fstype);
            println!("kind: {}", device_kind(&r.source));
            println!("opts: {}", r.options.join(","));
            if let Some((maj, min)) = r.maj_min {
                println!("dev: {maj}:{min}");
            }
            let f = findings(&r);
            if f.is_empty() {
                println!("findings: none");
            }
            for x in f {
                println!("finding: {x}");
            }
        }
        None => println!("root filesystem not found"),
    }
}
