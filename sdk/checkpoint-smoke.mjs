// Diff checkpoints end to end: do agent-like work in a sandbox, checkpoint it,
// restore onto a fresh sandbox, and require the two filesystems to match
// (paths, types, modes, sizes, mtimes, symlink targets, contents).
import { Jasmine } from "./typescript/dist/index.js";

const jasmine = new Jasmine();
const must = (cond, msg) => {
  if (!cond) throw new Error(msg);
};
const run = async (sbx, cmd) => {
  const r = await sbx.exec(cmd, { timeoutMs: 120_000 });
  must(r.exitCode === 0, `${cmd}\n-> ${JSON.stringify(r)}`);
  return r.stdout;
};

// Everything on the root filesystem except the agent's own directory.
const LIST = `cd / && { find / -xdev -mindepth 1 -path /.jasmine -prune -o -type d -printf '%p d %m %T@\\n';
find / -xdev -path /.jasmine -prune -o \\( -type f -o -type l \\) -printf '%p %y %m %s %T@ %l\\n'; } | sort`;
// Scratch files go to /dev/shm (another filesystem) so fingerprinting does not change what it measures.
const FP = `${LIST} > /dev/shm/fp.meta; find / -xdev -path /.jasmine -prune -o -type f -print0 | sort -z | xargs -0 md5sum > /dev/shm/fp.sum 2>/dev/null;
md5sum < /dev/shm/fp.meta; md5sum < /dev/shm/fp.sum; rm -f /dev/shm/fp.meta /dev/shm/fp.sum`;

const src = await jasmine.create();
// A typical agent session: clone-ish project, edits, an install, deletions, a symlink, odd modes and times.
await run(
  src,
  `set -e
mkdir -p /workspace/proj/src/pkg /workspace/proj/.git/objects && cd /workspace/proj
printf 'def add(a, b):\\n    return a + b\\n' > src/pkg/core.py
echo 'print("hi")' > src/main.py
head -c 200000 /dev/urandom > .git/objects/blob
ln -s src/main.py entry.py
chmod 750 src/main.py; chmod 4755 src/pkg/core.py
touch -d @1700000000 src/pkg/core.py
python3 -m venv /workspace/venv >/dev/null
rm -f /etc/hostname /usr/share/doc/*/copyright 2>/dev/null || true
rm -rf /usr/share/doc
mkdir -p /root/.cache && echo cached > /root/.cache/x`,
);
await src.exec("sync");
const before = await run(src, FP);

const t0 = performance.now();
const ck = await src.checkpoint();
const captureWall = performance.now() - t0;
must(ck.id.startsWith("ckpt_") && ck.base === "default", `bad checkpoint ${JSON.stringify(ck)}`);
must(ck.files > 0 && ck.deleted > 0, `expected files and deletions: ${JSON.stringify(ck)}`);

const t1 = performance.now();
const dst = await jasmine.restore(ck.id);
const restoreWall = performance.now() - t1;
const after = await run(dst, FP);
if (before !== after) {
  // Show what differs before failing.
  const dump = LIST;
  const [a, b] = [(await src.exec(dump)).stdout.split("\n"), (await dst.exec(dump)).stdout.split("\n")];
  const sa = new Set(a), sb = new Set(b);
  console.error("only in source:\n" + a.filter((l) => !sb.has(l)).slice(0, 40).join("\n"));
  console.error("only in restored:\n" + b.filter((l) => !sa.has(l)).slice(0, 40).join("\n"));
  throw new Error("restored filesystem differs from the source");
}
// The restored sandbox is a working sandbox.
must((await run(dst, "cd /workspace/proj && python3 entry.py")) === "hi\n", "restored code does not run");
must((await run(dst, "/workspace/venv/bin/python -c 'print(1)'")) === "1\n", "restored venv does not run");

// List / get / delete.
must((await jasmine.checkpoints({ sandbox: src.id })).some((c) => c.id === ck.id), "checkpoint not listed");
must((await jasmine.checkpoint(ck.id)).bytes === ck.bytes, "get mismatch");

// Compare with a full snapshot of the same sandbox (memory + disk).
const snap = await src.snapshot();

console.log(
  JSON.stringify({
    checkpoint_bytes: ck.bytes,
    files: ck.files,
    dirs: ck.dirs,
    symlinks: ck.symlinks,
    deleted: ck.deleted,
    capture_ms: ck.capture_ms,
    capture_wall_ms: Math.round(captureWall),
    restore_wall_ms: Math.round(restoreWall),
    restore_timings: dst.timings,
    snapshot_template: snap.name,
  }),
);

await jasmine.deleteCheckpoint(ck.id);
must(!(await jasmine.checkpoints()).some((c) => c.id === ck.id), "checkpoint not deleted");
await jasmine.request("DELETE", `/v1/templates/${encodeURIComponent(snap.name)}`);
await src.delete();
await dst.delete();
console.log("checkpoint smoke: ok");
