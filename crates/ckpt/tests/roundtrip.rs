//! Build a base tree, record its manifest, clone it, mutate the original,
//! capture, apply onto the clone, and require the two trees to be identical
//! (paths, kinds, modes, contents, symlink targets, mtimes).

use jasmine_ckpt::{apply, capture, read_manifest, write_manifest, Summary};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("jckpt-{tag}-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn set_mtime(p: &Path, s: i64) {
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    let ts = [libc::timespec { tv_sec: s as _, tv_nsec: 0 }, libc::timespec { tv_sec: s as _, tv_nsec: 0 }];
    assert_eq!(unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), ts.as_ptr(), libc::AT_SYMLINK_NOFOLLOW) }, 0);
}

/// Copy a tree preserving modes, symlinks and mtimes (dirs last).
fn clone_tree(src: &Path, dst: &Path) {
    let mut dirs = vec![];
    fn go(src: &Path, dst: &Path, dirs: &mut Vec<(PathBuf, i64, u32)>) {
        for e in fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            let (s, d) = (e.path(), dst.join(e.file_name()));
            let md = fs::symlink_metadata(&s).unwrap();
            if md.file_type().is_symlink() {
                symlink(fs::read_link(&s).unwrap(), &d).unwrap();
            } else if md.is_dir() {
                fs::create_dir(&d).unwrap();
                go(&s, &d, dirs);
                dirs.push((d, md.mtime(), md.mode()));
            } else {
                fs::copy(&s, &d).unwrap();
                fs::set_permissions(&d, md.permissions()).unwrap();
                set_mtime(&d, md.mtime());
            }
        }
    }
    go(src, dst, &mut dirs);
    for (d, t, m) in dirs {
        fs::set_permissions(&d, fs::Permissions::from_mode(m)).unwrap();
        set_mtime(&d, t);
    }
}

#[derive(Debug, PartialEq)]
enum Node {
    Dir { mode: u32, mtime: i64 },
    File { mode: u32, mtime: i64, data: Vec<u8> },
    Link { target: PathBuf },
}

fn state(root: &Path) -> BTreeMap<PathBuf, Node> {
    let mut out = BTreeMap::new();
    fn go(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Node>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(root).unwrap().to_path_buf();
            if rel.starts_with(".jasmine") {
                continue;
            }
            let md = fs::symlink_metadata(&p).unwrap();
            let node = if md.file_type().is_symlink() {
                Node::Link { target: fs::read_link(&p).unwrap() }
            } else if md.is_dir() {
                go(root, &p, out);
                Node::Dir { mode: md.mode() & 0o7777, mtime: md.mtime() }
            } else {
                Node::File { mode: md.mode() & 0o7777, mtime: md.mtime(), data: fs::read(&p).unwrap() }
            };
            out.insert(rel, node);
        }
    }
    go(root, root, &mut out);
    out
}

fn base_tree(root: &Path) {
    fs::create_dir_all(root.join("workspace/src")).unwrap();
    fs::create_dir_all(root.join("etc")).unwrap();
    fs::create_dir_all(root.join("doomed/deep/er")).unwrap();
    fs::create_dir_all(root.join(".jasmine")).unwrap();
    fs::write(root.join(".jasmine/agent"), b"agent").unwrap();
    fs::write(root.join("workspace/src/main.py"), b"print('v1')\n").unwrap();
    fs::write(root.join("workspace/README"), b"hello\n").unwrap();
    fs::write(root.join("etc/config"), b"a=1\n").unwrap();
    fs::write(root.join("doomed/deep/er/x"), b"x").unwrap();
    fs::write(root.join("becomes_dir"), b"file now").unwrap();
    symlink("src/main.py", root.join("workspace/link")).unwrap();
    for p in ["workspace/src/main.py", "workspace/README", "etc/config", "doomed/deep/er/x", "becomes_dir"] {
        set_mtime(&root.join(p), 1_600_000_000);
    }
    for p in ["workspace/src", "workspace", "etc", "doomed/deep/er", "doomed/deep", "doomed"] {
        set_mtime(&root.join(p), 1_600_000_000);
    }
}

fn roundtrip(mutate: impl FnOnce(&Path)) -> (Summary, Summary) {
    let a = tmp("a");
    let b = tmp("b");
    base_tree(&a);
    let mut man = Vec::new();
    write_manifest(&a, "default", &mut man).unwrap();
    clone_tree(&a, &b);
    std::thread::sleep(std::time::Duration::from_millis(20));
    mutate(&a);
    let m = read_manifest(&man[..]).unwrap();
    assert_eq!(m.base, "default");
    let mut ck = Vec::new();
    let cap = capture(&a, &m, &mut ck).unwrap();
    let app = apply(&b, &ck[..]).unwrap();
    assert_eq!(state(&a), state(&b), "trees differ after restore");
    // Reserved paths are never touched.
    assert_eq!(fs::read(b.join(".jasmine/agent")).unwrap(), b"agent");
    let _ = fs::remove_dir_all(&a);
    let _ = fs::remove_dir_all(&b);
    (cap, app)
}

#[test]
fn no_changes_is_empty() {
    let (cap, _) = roundtrip(|_| {});
    assert_eq!((cap.files, cap.dirs, cap.symlinks, cap.deleted), (0, 0, 0, 0));
}

#[test]
fn edits_adds_deletes() {
    let (cap, app) = roundtrip(|a| {
        fs::write(a.join("workspace/src/main.py"), b"print('v2')\n").unwrap();
        fs::create_dir_all(a.join("workspace/new/pkg")).unwrap();
        fs::write(a.join("workspace/new/pkg/mod.py"), b"x = 1\n").unwrap();
        fs::remove_file(a.join("workspace/README")).unwrap();
        fs::remove_dir_all(a.join("doomed")).unwrap();
        fs::remove_file(a.join("becomes_dir")).unwrap();
        fs::create_dir(a.join("becomes_dir")).unwrap();
        fs::write(a.join("becomes_dir/inner"), b"in").unwrap();
    });
    assert!(cap.files >= 3, "{cap:?}");
    // `doomed` collapses to one deletion (its children are implied).
    assert_eq!(cap.deleted, 2, "{cap:?}");
    assert_eq!(cap, Summary { skipped: 0, ..app });
}

#[test]
fn metadata_only_changes() {
    roundtrip(|a| {
        fs::set_permissions(a.join("etc/config"), fs::Permissions::from_mode(0o600)).unwrap();
        set_mtime(&a.join("workspace/src/main.py"), 1_700_000_000);
        fs::set_permissions(a.join("etc"), fs::Permissions::from_mode(0o700)).unwrap();
    });
}

#[test]
fn symlinks_retarget_and_dangling() {
    roundtrip(|a| {
        fs::remove_file(a.join("workspace/link")).unwrap();
        symlink("../etc/config", a.join("workspace/link")).unwrap();
        symlink("/nowhere", a.join("workspace/dangling")).unwrap();
    });
}

#[test]
fn file_replaced_by_symlink_and_large_file() {
    roundtrip(|a| {
        fs::remove_file(a.join("etc/config")).unwrap();
        symlink("/proc/self", a.join("etc/config")).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| i.wrapping_mul(2654435761) as u8).collect();
        fs::write(a.join("workspace/blob.bin"), big).unwrap();
    });
}

#[test]
fn rejects_unsafe_paths() {
    let b = tmp("evil");
    // Hand-built archive with one file entry at "../escape".
    let mut ck = b"JCK1".to_vec();
    ck.extend(7u32.to_le_bytes());
    ck.extend(b"default");
    ck.push(b'f');
    ck.extend(9u32.to_le_bytes());
    ck.extend(b"../escape");
    ck.extend([0u8; 4 * 3 + 8 + 4]);
    ck.extend(0u64.to_le_bytes());
    ck.push(b'E');
    assert!(apply(&b, &ck[..]).is_err());
    assert!(!b.parent().unwrap().join("escape").exists());
    let _ = fs::remove_dir_all(&b);
}
