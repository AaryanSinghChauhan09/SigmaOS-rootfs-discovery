#![forbid(unsafe_code)]
//! SigmaOS-rootfs-discovery — root filesystem identification.
//!
//! Uses `findmnt`/`lsblk`/`/proc/mounts` to identify the root
//! filesystem device, type, options, and backing device chain.

/// Root filesystem info.
#[derive(Debug, Clone, PartialEq)]
pub struct RootFs {
    pub source: String,
    pub fstype: String,
    pub options: Vec<String>,
    pub target: String,
    pub maj_min: Option<(u32, u32)>,
    pub device_path: Option<String>, // resolved /dev path if source is UUID=/LABEL=
}

/// Parse `findmnt -n -o SOURCE,TARGET,FSTYPE,OPTIONS /` output.
pub fn parse_findmnt(text: &str) -> Option<RootFs> {
    let line = text.lines().next()?.trim();
    // SOURCE may contain spaces if escaped; findmnt -n uses \x20? Assume simple split.
    let mut parts = line.split_whitespace();
    let source = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let fstype = parts.next()?.to_string();
    let options = parts
        .next()
        .unwrap_or("")
        .split(',')
        .map(str::to_string)
        .collect();
    Some(RootFs {
        source,
        fstype,
        options,
        target,
        maj_min: None,
        device_path: None,
    })
}

/// Parse `/proc/mounts` (or mtab) for the root entry "/".
pub fn parse_mounts_root(text: &str) -> Option<RootFs> {
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 4 && f[1] == "/" {
            return Some(RootFs {
                source: f[0].to_string(),
                fstype: f[2].to_string(),
                options: f[3].split(',').map(str::to_string).collect(),
                target: "/".into(),
                maj_min: None,
                device_path: None,
            });
        }
    }
    None
}

/// Parse `/proc/self/mountinfo` for the root entry, returning
/// (maj,min,root, mountpoint). Format: id parent maj:min root mnt opts...
pub fn parse_mountinfo_root(text: &str) -> Option<((u32, u32), String)> {
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 5 {
            // mount point is field 4; find the entry whose mnt is "/"
            // optional fields between mnt and fs-type complicate this;
            // field 4 is mount point per proc(5).
            if f[4] == "/" {
                let (maj, min) = f[2]
                    .split_once(':')
                    .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))?;
                return Some(((maj, min), f[3].to_string()));
            }
        }
    }
    None
}

/// Parse `lsblk -n -o NAME,TYPE,MOUNTPOINTS` tree for the device backing "/".
pub fn parse_lsblk(text: &str) -> Vec<(String, String, String)> {
    text.lines()
        .filter_map(|l| {
            let t = l.trim();
            if t.is_empty() {
                return None;
            }
            // columns: NAME TYPE MOUNTPOINTS (mountpoints may be empty/multi)
            let mut it = t.split_whitespace();
            let name = it.next()?.to_string();
            let ty = it.next()?.to_string();
            let mnt = it.next().unwrap_or("").to_string();
            Some((name, ty, mnt))
        })
        .collect()
}

/// Resolve a findmnt source like UUID=xxx or LABEL=yyy via blkid.
pub fn resolve_source(source: &str) -> Option<String> {
    if source.starts_with("UUID=") || source.starts_with("LABEL=") {
        // caller should run `blkid -o device -t <token>`
        return None;
    }
    if source.starts_with("/dev/") {
        return Some(source.to_string());
    }
    // mapper paths like /dev/mapper/... already covered
    None
}

/// Classify the root device kind.
pub fn device_kind(source: &str) -> &'static str {
    if source.starts_with("/dev/mapper/") || source.starts_with("/dev/dm-") {
        "lvm/dm"
    } else if source.starts_with("/dev/nvme") {
        "nvme"
    } else if source.starts_with("/dev/sd") {
        "scsi/sata"
    } else if source.starts_with("/dev/mmcblk") {
        "mmc"
    } else if source.contains("overlay") {
        "overlay"
    } else {
        "other"
    }
}

/// Risk findings: ro root, noatime missing, tmpfs root, etc.
pub fn findings(root: &RootFs) -> Vec<String> {
    let mut f = Vec::new();
    let opts: Vec<&str> = root.options.iter().map(String::as_str).collect();
    if opts.contains(&"ro") {
        f.push("root mounted read-only".into());
    }
    if opts.contains(&"errors=remount-ro") { /* normal */
    } else if !opts.iter().any(|o| o.starts_with("errors=")) {
        f.push("no errors= mount option".into());
    }
    if root.fstype == "tmpfs" || root.fstype == "ramfs" {
        f.push("root on volatile fs — changes lost on reboot".into());
    }
    if !opts.contains(&"relatime") && !opts.contains(&"noatime") {
        f.push("no relatime/noatime — excessive atime writes".into());
    }
    f
}

/// Live root info: /proc/mounts merged with mountinfo maj:min.
pub fn live_root() -> Option<RootFs> {
    let text = std::fs::read_to_string("/proc/mounts").ok()?;
    let mut r = parse_mounts_root(&text)?;
    if let Ok(mi) = std::fs::read_to_string("/proc/self/mountinfo") {
        if let Some(((maj, min), _)) = parse_mountinfo_root(&mi) {
            r.maj_min = Some((maj, min));
        }
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn findmnt_parse() {
        let r = parse_findmnt("/dev/nvme0n1p2 / ext4 rw,relatime,errors=remount-ro 0 0\n").unwrap();
        assert_eq!(r.source, "/dev/nvme0n1p2");
        assert_eq!(r.fstype, "ext4");
        assert!(r.options.contains(&"relatime".to_string()));
    }

    #[test]
    fn mounts_root() {
        let t = "tmpfs /run tmpfs rw 0 0\n/dev/sda1 / ext4 rw,relatime 0 0\n";
        let r = parse_mounts_root(t).unwrap();
        assert_eq!(r.source, "/dev/sda1");
        assert_eq!(r.fstype, "ext4");
        assert!(r.options.contains(&"relatime".to_string()));
    }

    #[test]
    fn mountinfo_root() {
        let t = "24 1 259:2 / / rw,relatime - ext4 /dev/nvme0n1p2 rw\n";
        let ((maj, min), root) = parse_mountinfo_root(t).unwrap();
        assert_eq!((maj, min), (259, 2));
        assert_eq!(root, "/");
    }

    #[test]
    fn findings_ro() {
        let r = RootFs {
            source: "/dev/x".into(),
            fstype: "ext4".into(),
            options: vec!["ro".into(), "relatime".into()],
            target: "/".into(),
            maj_min: None,
            device_path: None,
        };
        let f = findings(&r);
        assert!(f.iter().any(|s| s.contains("read-only")));
    }

    #[test]
    fn kind() {
        assert_eq!(device_kind("/dev/nvme0n1p2"), "nvme");
        assert_eq!(device_kind("/dev/mapper/vg-root"), "lvm/dm");
    }
}
