//! Dependencies point one way: no crate of this workspace depends on `mxkit-host`, and it opens no socket.

use std::path::Path;

#[test]
fn no_protocol_crate_depends_on_the_host_crate() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut others = 0;
    for entry in std::fs::read_dir(crates).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap() == "mxkit-host" {
            continue;
        }
        let manifest = std::fs::read_to_string(path.join("Cargo.toml")).unwrap();
        for line in manifest.lines() {
            let line = line.trim();
            assert!(
                line.starts_with('#') || !line.contains("mxkit-host"),
                "{}: {line}",
                path.display()
            );
        }
        others += 1;
    }
    assert!(others >= 3, "the protocol crates were not found");
}

#[test]
fn the_host_crate_opens_no_socket() {
    fn check(directory: &Path) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check(&path);
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for socket in ["std::net", "std::os::unix::net", "TcpStream", "UdpSocket"] {
                assert!(!source.contains(socket), "{}: {socket}", path.display());
            }
        }
    }
    check(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
