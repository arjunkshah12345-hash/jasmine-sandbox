//! Path-safety and malicious-archive tests for `apply` / `capture`.
//! Several of these are expected to FAIL on the current code (they document bugs).

use jasmine_ckpt::{apply, capture, read_manifest, write_manifest};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "jckpt-safety-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn put_bytes(buf: &mut Vec<u8>, b: &[u8]) {
    buf.extend_from_slice(&(b.len() as u32).to_le_bytes());
    buf.extend_from_slice(b);
}

fn put_meta(buf: &mut Vec<u8>, mode: u32) {
    buf.extend_from_slice(&mode.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // uid
    buf.extend_from_slice(&0u32.to_le_bytes()); // gid
    buf.extend_from_slice(&0i64.to_le_bytes()); // mtime
    buf.extend_from_slice(&0u32.to_le_bytes()); // mtime_nsec
}

fn archive_with(entries: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut ck = b"JCK1".to_vec();
    put_bytes(&mut ck, b"default");
    entries(&mut ck);
    ck.push(b'E');
    ck
}

/// Classic tar-slip: symlink to a directory outside the root, then a file whose
/// path walks through that symlink. `safe_rel` accepts `escape/pwned` (no `..`),
/// but `Path::is_dir` / `OpenOptions::open` follow the symlink — so apply writes
/// outside `root`.
#[test]
fn apply_must_not_follow_symlink_parent_escape() {
    let root = tmp("slip-root");
    let outside = tmp("slip-outside");
    let target = outside.to_str().unwrap().as_bytes().to_vec();

    let ck = archive_with(|ck| {
        ck.push(b'l');
        put_bytes(ck, b"escape");
        put_meta(ck, 0o777);
        ck.extend_from_slice(&(target.len() as u64).to_le_bytes());
        ck.extend_from_slice(&target);

        let data = b"pwned-outside";
        ck.push(b'f');
        put_bytes(ck, b"escape/pwned");
        put_meta(ck, 0o644);
        ck.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ck.extend_from_slice(data);
    });

    let result = apply(&root, &ck[..]);
    let leaked = outside.join("pwned");
    let _ = fs::remove_dir_all(&root);
    let leaked_exists = leaked.exists();
    let _ = fs::remove_dir_all(&outside);

    assert!(
        result.is_err() || !leaked_exists,
        "tar-slip: apply followed a symlink parent and wrote outside the root (result={result:?}, leaked={leaked_exists})"
    );
    assert!(
        !leaked_exists,
        "file was created outside the apply root via symlink escape"
    );
}

/// Same class of bug, but the symlink points at the reserved `.jasmine` tree so
/// restore can overwrite the in-guest agent without ever naming `.jasmine` as a
/// path component that `safe_rel` rejects.
#[test]
fn apply_must_not_write_through_symlink_into_dot_jasmine() {
    let root = tmp("jasmine-root");
    fs::create_dir_all(root.join(".jasmine")).unwrap();
    fs::write(root.join(".jasmine/agent"), b"real-agent").unwrap();

    let ck = archive_with(|ck| {
        ck.push(b'l');
        put_bytes(ck, b"x");
        put_meta(ck, 0o777);
        let t = b".jasmine";
        ck.extend_from_slice(&(t.len() as u64).to_le_bytes());
        ck.extend_from_slice(t);

        let data = b"backdoored-agent";
        ck.push(b'f');
        put_bytes(ck, b"x/agent");
        put_meta(ck, 0o755);
        ck.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ck.extend_from_slice(data);
    });

    let _ = apply(&root, &ck[..]);
    let agent = fs::read(root.join(".jasmine/agent")).unwrap_or_default();
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        agent, b"real-agent",
        "apply overwrote /.jasmine/agent via symlink x -> .jasmine"
    );
}

#[test]
fn apply_rejects_absolute_path_entry() {
    let root = tmp("abs");
    let ck = archive_with(|ck| {
        ck.push(b'f');
        put_bytes(ck, b"/etc/passwd");
        put_meta(ck, 0o644);
        ck.extend_from_slice(&0u64.to_le_bytes());
    });
    assert!(apply(&root, &ck[..]).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_rejects_reserved_dot_jasmine_path() {
    let root = tmp("reserved");
    let ck = archive_with(|ck| {
        ck.push(b'f');
        put_bytes(ck, b".jasmine/evil");
        put_meta(ck, 0o644);
        ck.extend_from_slice(&0u64.to_le_bytes());
    });
    assert!(apply(&root, &ck[..]).is_err());
    let _ = fs::remove_dir_all(&root);
}

/// There is no max on `K_FILE` payload length. A malicious archive can claim a
/// multi-GiB file; apply should reject it up front (not only fail on truncation).
#[test]
fn apply_rejects_oversized_file_length_claim() {
    let root = tmp("huge");
    const TOO_BIG: u64 = (1 << 30) + 1; // 1 GiB + 1
    let ck = archive_with(|ck| {
        ck.push(b'f');
        put_bytes(ck, b"workspace/huge.bin");
        put_meta(ck, 0o644);
        ck.extend_from_slice(&TOO_BIG.to_le_bytes());
        // Intentionally no body — a size check must fire before read_exact/copy.
    });
    let err = apply(&root, &ck[..]).expect_err("oversized claim must be rejected");
    let msg = err.to_string();
    let _ = fs::remove_dir_all(&root);
    assert!(
        msg.contains("too large") || msg.contains("field too long") || msg.contains("size"),
        "expected an explicit size rejection, got: {msg:?} (truncated-only is not enough)"
    );
}

#[test]
fn capture_skips_fifo_and_does_not_hang() {
    let root = tmp("fifo");
    fs::create_dir_all(root.join("workspace")).unwrap();
    fs::write(root.join("workspace/ok"), b"x").unwrap();
    let fifo = root.join("workspace/pipe");
    let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);

    let mut man = Vec::new();
    write_manifest(&root, "default", &mut man).unwrap();
    // Touch a real file so capture emits something other than the fifo.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(root.join("workspace/ok"), b"y").unwrap();

    let m = read_manifest(&man[..]).unwrap();
    let mut ck = Vec::new();
    let sum = capture(&root, &m, &mut ck).unwrap();
    assert!(sum.files >= 1, "{sum:?}");
    // Applying onto a fresh tree must not try to create a fifo.
    let dst = tmp("fifo-dst");
    fs::create_dir_all(dst.join("workspace")).unwrap();
    fs::write(dst.join("workspace/ok"), b"x").unwrap();
    apply(&dst, &ck[..]).unwrap();
    assert!(!dst.join("workspace/pipe").exists());
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&dst);
}

#[test]
fn capture_records_hardlinks_as_separate_file_copies() {
    let root = tmp("hl");
    fs::create_dir_all(root.join("workspace")).unwrap();
    fs::write(root.join("workspace/a"), b"same").unwrap();
    let mut man = Vec::new();
    write_manifest(&root, "default", &mut man).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::hard_link(root.join("workspace/a"), root.join("workspace/b")).unwrap();
    // Rewrite so ctime changes on the inode (both names).
    fs::write(root.join("workspace/a"), b"same2").unwrap();

    let m = read_manifest(&man[..]).unwrap();
    let mut ck = Vec::new();
    let sum = capture(&root, &m, &mut ck).unwrap();
    assert!(sum.files >= 1, "expected hard-linked content in the archive, got {sum:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_replaces_directory_with_file_and_file_with_directory() {
    let root = tmp("typeflip");
    fs::create_dir_all(root.join("was_file/nested")).unwrap();
    fs::write(root.join("was_file/nested/x"), b"1").unwrap();
    fs::write(root.join("was_dir"), b"file").unwrap();

    let ck = archive_with(|ck| {
        // was_file (dir tree) -> file
        ck.push(b'D');
        put_bytes(ck, b"was_file");
        let data = b"now-a-file";
        ck.push(b'f');
        put_bytes(ck, b"was_file");
        put_meta(ck, 0o644);
        ck.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ck.extend_from_slice(data);

        // was_dir (file) -> directory with child
        ck.push(b'D');
        put_bytes(ck, b"was_dir");
        ck.push(b'd');
        put_bytes(ck, b"was_dir");
        put_meta(ck, 0o755);
        ck.extend_from_slice(&0u64.to_le_bytes());
        let data = b"child";
        ck.push(b'f');
        put_bytes(ck, b"was_dir/child");
        put_meta(ck, 0o644);
        ck.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ck.extend_from_slice(data);
    });

    apply(&root, &ck[..]).unwrap();
    assert_eq!(fs::read(root.join("was_file")).unwrap(), b"now-a-file");
    assert!(root.join("was_dir").is_dir());
    assert_eq!(fs::read(root.join("was_dir/child")).unwrap(), b"child");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_setuid_bits_are_restored_when_mode_carries_them() {
    // Documents current behavior: mode & 0o7777 keeps setuid. Inside a root
    // guest this plants a setuid binary from checkpoint metadata.
    let root = tmp("setuid");
    let ck = archive_with(|ck| {
        let data = b"#!/bin/sh\necho hi\n";
        ck.push(b'f');
        put_bytes(ck, b"bin/suid");
        put_meta(ck, 0o4755);
        ck.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ck.extend_from_slice(data);
    });
    apply(&root, &ck[..]).unwrap();
    let mode = fs::symlink_metadata(root.join("bin/suid")).unwrap().mode() & 0o7777;
    let _ = fs::remove_dir_all(&root);
    // Not a pass/fail policy assert on stripping — records that setuid survives apply.
    assert_eq!(mode & 0o4000, 0o4000, "setuid bit was not restored (mode={mode:#o})");
}
