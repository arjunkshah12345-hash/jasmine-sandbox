//! Diff checkpoints.
//!
//! Agents rarely keep live state in memory between tool calls: what matters is
//! the filesystem. So instead of a memory snapshot (hundreds of MB), a
//! checkpoint here is just what changed on disk since the template was built:
//! changed or new files, directories and symlinks with their metadata, plus the
//! paths that were deleted. It is replayed onto a fresh sandbox from the same
//! template.
//!
//! - [`write_manifest`] runs once at template build (and at snapshot time). It
//!   records every path on the root filesystem with its ctime.
//! - [`capture`] walks the tree again. An entry is in the checkpoint if its path
//!   is new or its ctime differs from the manifest, so the guest clock does not
//!   need to be right. Paths in the manifest that are gone become deletions.
//! - [`apply`] replays a checkpoint onto a tree built from the same base.
//!
//! The walk stays on the root filesystem's device (so /proc, /sys, /dev, /run
//! and FUSE mounts are skipped) and skips `.jasmine`. Sockets, FIFOs and device
//! nodes are skipped. Hard links come back as separate copies.

use std::collections::HashMap;
use std::ffi::{CString, OsStr};
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

pub const MANIFEST_MAGIC: &[u8] = b"JMAN1 ";
pub const ARCHIVE_MAGIC: &[u8] = b"JCK1";
/// Top-level entries never captured (the agent and checkpoint files live there).
pub const SKIP_TOP: &[&str] = &[".jasmine"];

const K_DELETE: u8 = b'D';
const K_DIR: u8 = b'd';
const K_FILE: u8 = b'f';
const K_LINK: u8 = b'l';
const K_END: u8 = b'E';

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Summary {
    pub base: String,
    pub files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    pub deleted: u64,
    pub skipped: u64,
    /// Bytes of file contents (not counting metadata).
    pub content_bytes: u64,
}

impl Summary {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"base\":{},\"files\":{},\"dirs\":{},\"symlinks\":{},\"deleted\":{},\"skipped\":{},\"content_bytes\":{}}}",
            json_str(&self.base),
            self.files,
            self.dirs,
            self.symlinks,
            self.deleted,
            self.skipped,
            self.content_bytes
        )
    }
}

fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Visit every entry under `root` on root's device, parents before children,
/// in sorted order. `rel` is the path relative to root (never empty).
fn walk(root: &Path, mut f: impl FnMut(&[u8], &fs::Metadata) -> io::Result<()>) -> io::Result<u64> {
    let dev = fs::symlink_metadata(root)?.dev();
    let mut skipped = 0u64;
    let mut stack: Vec<PathBuf> = vec![PathBuf::new()];
    while let Some(dir) = stack.pop() {
        let rd = match fs::read_dir(root.join(&dir)) {
            Ok(rd) => rd,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        let mut names: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.file_name())).collect();
        names.sort();
        let mut subdirs = Vec::new();
        for name in names {
            let rel = dir.join(&name);
            if dir.as_os_str().is_empty() && SKIP_TOP.iter().any(|s| OsStr::new(s) == name) {
                continue;
            }
            let md = match fs::symlink_metadata(root.join(&rel)) {
                Ok(m) => m,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            if md.dev() != dev {
                continue; // another filesystem mounted here
            }
            let ft = md.file_type();
            if !(ft.is_dir() || ft.is_file() || ft.is_symlink()) {
                skipped += 1;
                continue;
            }
            f(rel.as_os_str().as_bytes(), &md)?;
            if ft.is_dir() {
                subdirs.push(rel);
            }
        }
        // Reverse so the stack pops them in sorted order.
        stack.extend(subdirs.into_iter().rev());
    }
    Ok(skipped)
}

/// Record every path under `root` with its ctime into `out`, tagged with the
/// name of the base (template) it describes.
pub fn write_manifest(root: &Path, base: &str, out: &mut impl Write) -> io::Result<u64> {
    if base.contains('\n') {
        return Err(bad("base name contains a newline"));
    }
    let mut w = BufWriter::new(out);
    w.write_all(MANIFEST_MAGIC)?;
    w.write_all(base.as_bytes())?;
    w.write_all(b"\n")?;
    let mut n = 0u64;
    walk(root, |rel, md| {
        w.write_all(rel)?;
        w.write_all(&[0])?;
        w.write_all(format!("{}.{}", md.ctime(), md.ctime_nsec()).as_bytes())?;
        w.write_all(&[0])?;
        n += 1;
        Ok(())
    })?;
    w.flush()?;
    Ok(n)
}

/// Write a manifest to `path` atomically.
pub fn write_manifest_file(root: &Path, base: &str, path: &Path) -> io::Result<u64> {
    let tmp = path.with_extension("tmp");
    let n = write_manifest(root, base, &mut fs::File::create(&tmp)?)?;
    fs::rename(&tmp, path)?;
    Ok(n)
}

pub struct Manifest {
    pub base: String,
    pub entries: HashMap<Vec<u8>, (i64, i64)>,
}

pub fn read_manifest(r: impl Read) -> io::Result<Manifest> {
    let mut r = BufReader::new(r);
    let mut line = Vec::new();
    r.read_until(b'\n', &mut line)?;
    let head = line.strip_prefix(MANIFEST_MAGIC).ok_or_else(|| bad("not a manifest"))?;
    let base = String::from_utf8_lossy(head.strip_suffix(b"\n").unwrap_or(head)).into_owned();
    let mut entries = HashMap::new();
    loop {
        let mut path = Vec::new();
        if r.read_until(0, &mut path)? == 0 {
            break;
        }
        path.pop();
        let mut t = Vec::new();
        r.read_until(0, &mut t)?;
        t.pop();
        let t = std::str::from_utf8(&t).map_err(|_| bad("bad ctime"))?;
        let (s, ns) = t.split_once('.').ok_or_else(|| bad("bad ctime"))?;
        let c = (s.parse().map_err(|_| bad("bad ctime"))?, ns.parse().map_err(|_| bad("bad ctime"))?);
        entries.insert(path, c);
    }
    Ok(Manifest { base, entries })
}

fn put_bytes(w: &mut impl Write, b: &[u8]) -> io::Result<()> {
    w.write_all(&(b.len() as u32).to_le_bytes())?;
    w.write_all(b)
}

fn put_meta(w: &mut impl Write, md: &fs::Metadata) -> io::Result<()> {
    w.write_all(&md.mode().to_le_bytes())?;
    w.write_all(&md.uid().to_le_bytes())?;
    w.write_all(&md.gid().to_le_bytes())?;
    w.write_all(&md.mtime().to_le_bytes())?;
    w.write_all(&(md.mtime_nsec() as u32).to_le_bytes())
}

/// Write the changes under `root` relative to `manifest` to `out`.
pub fn capture(root: &Path, manifest: &Manifest, out: &mut impl Write) -> io::Result<Summary> {
    let mut w = BufWriter::with_capacity(1 << 20, out);
    w.write_all(ARCHIVE_MAGIC)?;
    put_bytes(&mut w, manifest.base.as_bytes())?;
    let mut s = Summary { base: manifest.base.clone(), ..Default::default() };
    let mut seen: std::collections::HashSet<Vec<u8>> = std::collections::HashSet::with_capacity(manifest.entries.len());
    let mut buf = vec![0u8; 1 << 16];
    let walk_skipped = walk(root, |rel, md| {
        seen.insert(rel.to_vec());
        if manifest.entries.get(rel) == Some(&(md.ctime(), md.ctime_nsec())) {
            return Ok(());
        }
        let ft = md.file_type();
        let full = root.join(OsStr::from_bytes(rel));
        if ft.is_symlink() {
            let target = fs::read_link(&full)?;
            w.write_all(&[K_LINK])?;
            put_bytes(&mut w, rel)?;
            put_meta(&mut w, md)?;
            let t = target.as_os_str().as_bytes();
            w.write_all(&(t.len() as u64).to_le_bytes())?;
            w.write_all(t)?;
            s.symlinks += 1;
        } else if ft.is_dir() {
            w.write_all(&[K_DIR])?;
            put_bytes(&mut w, rel)?;
            put_meta(&mut w, md)?;
            w.write_all(&0u64.to_le_bytes())?;
            s.dirs += 1;
        } else {
            let mut f = match fs::File::open(&full) {
                Ok(f) => f,
                Err(_) => {
                    s.skipped += 1;
                    return Ok(());
                }
            };
            let len = md.len();
            if len > MAX_FILE {
                return Err(bad(format!(
                    "{} is {len} bytes; a checkpoint holds files up to {MAX_FILE} bytes. Move it out of the sandbox's disk (an S3 mount or the template) and checkpoint again",
                    String::from_utf8_lossy(rel)
                )));
            }
            w.write_all(&[K_FILE])?;
            put_bytes(&mut w, rel)?;
            put_meta(&mut w, md)?;
            w.write_all(&len.to_le_bytes())?;
            // Exactly `len` bytes: if the file shrank while we read it, pad with zeros.
            let mut left = len;
            while left > 0 {
                let want = left.min(buf.len() as u64) as usize;
                let n = f.read(&mut buf[..want])?;
                if n == 0 {
                    buf[..want].fill(0);
                    w.write_all(&buf[..want])?;
                    left -= want as u64;
                    continue;
                }
                w.write_all(&buf[..n])?;
                left -= n as u64;
            }
            s.files += 1;
            s.content_bytes += len;
        }
        Ok(())
    })?;
    s.skipped += walk_skipped;
    // Deletions: in the manifest, gone now. Skip children of a deleted directory.
    let mut gone: Vec<&Vec<u8>> = manifest.entries.keys().filter(|p| !seen.contains(*p)).collect();
    gone.sort();
    let mut last: Option<&[u8]> = None;
    for p in gone {
        if let Some(l) = last {
            if p.len() > l.len() && p.starts_with(l) && p[l.len()] == b'/' {
                continue;
            }
        }
        w.write_all(&[K_DELETE])?;
        put_bytes(&mut w, p)?;
        s.deleted += 1;
        last = Some(p);
    }
    w.write_all(&[K_END])?;
    w.flush()?;
    Ok(s)
}

fn get<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0u8; N];
    r.read_exact(&mut b)?;
    Ok(b)
}

fn get_bytes(r: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let n = u32::from_le_bytes(get(r)?) as usize;
    if n > max {
        return Err(bad("field too long"));
    }
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

/// Largest single file a checkpoint may carry. Bigger files belong in an image or a mount.
pub const MAX_FILE: u64 = 1 << 30;

/// Refuse any entry whose parent directories include a symlink. Capture never walks through
/// symlinks, so a real checkpoint cannot contain such a path; a crafted one could use it to
/// write or delete outside `root` (or into a reserved path) via a link it created earlier.
fn no_symlink_ancestors(root: &Path, rel: &Path) -> io::Result<()> {
    let mut cur = root.to_path_buf();
    if let Some(parent) = rel.parent() {
        for c in parent.components() {
            cur.push(c);
            match fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(bad(format!("checkpoint path goes through a symlink: {:?}", rel)));
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

/// A checkpoint path must be relative and stay inside the root.
fn safe_rel(rel: &[u8]) -> io::Result<&Path> {
    let p = Path::new(OsStr::from_bytes(rel));
    if rel.is_empty() || rel.contains(&0) || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(bad(format!("unsafe path in checkpoint: {:?}", String::from_utf8_lossy(rel))));
    }
    if p.components().next().is_some_and(|c| SKIP_TOP.iter().any(|s| c.as_os_str() == OsStr::new(s))) {
        return Err(bad("checkpoint touches a reserved path"));
    }
    Ok(p)
}

fn set_times(path: &Path, s: i64, ns: u32) -> io::Result<()> {
    let c = CString::new(path.as_os_str().as_bytes()).map_err(|_| bad("NUL in path"))?;
    let ts = [
        libc::timespec { tv_sec: s as libc::time_t, tv_nsec: ns as _ },
        libc::timespec { tv_sec: s as libc::time_t, tv_nsec: ns as _ },
    ];
    // SAFETY: valid C string and two timespecs.
    if unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), ts.as_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Ownership is restored only when running as root; elsewhere (tests) it is kept.
fn chown(path: &Path, uid: u32, gid: u32) -> io::Result<()> {
    // SAFETY: plain syscall.
    if unsafe { libc::geteuid() } != 0 {
        return Ok(());
    }
    std::os::unix::fs::lchown(path, Some(uid), Some(gid))
}

/// Replay a checkpoint onto `root`. Returns what it contained.
pub fn apply(root: &Path, input: impl Read) -> io::Result<Summary> {
    let mut r = BufReader::with_capacity(1 << 20, input);
    if get::<4>(&mut r)? != ARCHIVE_MAGIC {
        return Err(bad("not a checkpoint"));
    }
    let mut s = Summary { base: String::from_utf8_lossy(&get_bytes(&mut r, 4096)?).into_owned(), ..Default::default() };
    // Directory times are set last: creating entries inside a directory changes its mtime.
    let mut dir_times: Vec<(PathBuf, fs::Permissions, i64, u32)> = Vec::new();
    // Original times of every existing directory whose entries we change. A file that was
    // edited in place keeps its parent's mtime, but restoring it recreates the entry, so
    // put those times back at the end (unless the checkpoint carries the directory itself).
    let mut parent_times: std::collections::HashMap<PathBuf, (i64, u32)> = std::collections::HashMap::new();
    let mut remember = |p: &Path| {
        let mut cur = p.parent();
        while let Some(d) = cur {
            if parent_times.contains_key(d) {
                return;
            }
            if let Ok(m) = fs::symlink_metadata(d) {
                if m.is_dir() {
                    parent_times.insert(d.to_path_buf(), (m.mtime(), m.mtime_nsec() as u32));
                    return;
                }
            }
            cur = d.parent();
        }
    };
    loop {
        let kind = get::<1>(&mut r)?[0];
        if kind == K_END {
            break;
        }
        let rel = get_bytes(&mut r, 1 << 16)?;
        let rel = safe_rel(&rel)?;
        no_symlink_ancestors(root, rel)?;
        let path = root.join(rel);
        remember(&path);
        if kind == K_DELETE {
            remove_any(&path)?;
            s.deleted += 1;
            continue;
        }
        let mode = u32::from_le_bytes(get(&mut r)?);
        let uid = u32::from_le_bytes(get(&mut r)?);
        let gid = u32::from_le_bytes(get(&mut r)?);
        let mt_s = i64::from_le_bytes(get(&mut r)?);
        let mt_ns = u32::from_le_bytes(get(&mut r)?);
        let len = u64::from_le_bytes(get(&mut r)?);
        if kind == K_FILE && len > MAX_FILE {
            return Err(bad(format!("file too large for a checkpoint ({len} bytes; max {MAX_FILE})")));
        }
        if let Some(parent) = path.parent() {
            if !parent.is_dir() {
                remove_any(parent)?;
                fs::create_dir_all(parent)?;
            }
        }
        let perm = fs::Permissions::from_mode(mode & 0o7777);
        match kind {
            K_DIR => {
                match fs::symlink_metadata(&path) {
                    Ok(m) if m.is_dir() => {}
                    Ok(_) => {
                        fs::remove_file(&path)?;
                        fs::create_dir(&path)?;
                    }
                    Err(_) => fs::create_dir(&path)?,
                }
                chown(&path, uid, gid)?;
                dir_times.push((path, perm, mt_s, mt_ns));
                s.dirs += 1;
            }
            K_FILE => {
                remove_any(&path)?;
                let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
                let copied = io::copy(&mut (&mut r).take(len), &mut f)?;
                if copied != len {
                    return Err(bad("truncated checkpoint"));
                }
                drop(f);
                // chown first: it clears setuid/setgid bits that chmod then restores.
                chown(&path, uid, gid)?;
                fs::set_permissions(&path, perm)?;
                set_times(&path, mt_s, mt_ns)?;
                s.files += 1;
                s.content_bytes += len;
            }
            K_LINK => {
                if len > 1 << 16 {
                    return Err(bad("symlink target too long"));
                }
                let mut t = vec![0u8; len as usize];
                r.read_exact(&mut t)?;
                remove_any(&path)?;
                std::os::unix::fs::symlink(OsStr::from_bytes(&t), &path)?;
                chown(&path, uid, gid)?;
                let _ = set_times(&path, mt_s, mt_ns);
                s.symlinks += 1;
            }
            k => return Err(bad(format!("unknown entry kind {k}"))),
        }
    }
    let explicit: std::collections::HashSet<PathBuf> = dir_times.iter().map(|d| d.0.clone()).collect();
    let mut restore: Vec<(PathBuf, (i64, u32))> = parent_times.into_iter().filter(|(p, _)| !explicit.contains(p)).collect();
    restore.sort_by_key(|(p, _)| std::cmp::Reverse(p.components().count()));
    for (p, (s_, ns)) in restore {
        if fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false) {
            set_times(&p, s_, ns)?;
        }
    }
    // Deepest first, so a read-only directory never blocks its children.
    for (p, perm, s_, ns) in dir_times.into_iter().rev() {
        fs::set_permissions(&p, perm)?;
        set_times(&p, s_, ns)?;
    }
    Ok(s)
}

/// `jasmine-agent checkpoint <manifest BASE | capture OUT | apply IN | drop PATH>`,
/// run inside the guest. Prints a JSON summary on success. Exit 3: no manifest.
pub fn cli(args: &[String]) -> i32 {
    let root = Path::new(std::env::var_os("JASMINE_CKPT_ROOT").map(PathBuf::from).as_deref().unwrap_or(Path::new("/"))).to_path_buf();
    let manifest_path = root.join(".jasmine/manifest");
    let res: io::Result<String> = (|| match args {
        [cmd, base] if cmd == "manifest" => {
            fs::create_dir_all(root.join(".jasmine"))?;
            let n = write_manifest_file(&root, base, &manifest_path)?;
            Ok(format!("{{\"base\":{},\"entries\":{n}}}", json_str(base)))
        }
        [cmd, out] if cmd == "capture" => {
            let m = match fs::File::open(&manifest_path) {
                Ok(f) => read_manifest(f)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    eprintln!("no checkpoint manifest: this sandbox's template was built before checkpoints existed; rebuild it");
                    std::process::exit(3);
                }
                Err(e) => return Err(e),
            };
            let s = capture(&root, &m, &mut fs::File::create(out)?)?;
            Ok(s.to_json())
        }
        [cmd, input] if cmd == "apply" => Ok(apply(&root, fs::File::open(input)?)?.to_json()),
        [cmd, path] if cmd == "drop" => {
            let _ = fs::remove_file(path);
            Ok("{}".into())
        }
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "usage: checkpoint <manifest BASE | capture OUT | apply IN | drop PATH>")),
    })();
    match res {
        Ok(j) => {
            println!("{j}");
            0
        }
        Err(e) => {
            eprintln!("checkpoint: {e}");
            1
        }
    }
}
