import type { Metadata } from "next";
import { Code, Callout } from "@/components/docs/kit";
import { Prose, DocTitle } from "@/components/docs/prose";

export const metadata: Metadata = {
  title: "Diff checkpoints: portable filesystem state for AI agent sandboxes · Jasmine",
  description:
    "Save only the files a sandbox changed since its template (kilobytes, not a memory image), then restore onto a fresh sandbox. How checkpoints differ from pause and snapshot.",
  alternates: { canonical: "/docs/checkpoints/" },
};

export default function Checkpoints() {
  return (
    <>
      <DocTitle kicker="Build" title="Diff checkpoints">
        A checkpoint is the files a sandbox changed since its template was built — usually kilobytes — plus env and labels. Replay it onto a fresh sandbox from the same base.
      </DocTitle>
      <Prose>
        <h2 id="vs">Checkpoint vs pause vs snapshot</h2>
        <table>
          <thead>
            <tr>
              <th></th>
              <th>Checkpoint</th>
              <th>Pause / resume</th>
              <th>Snapshot</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td>What it stores</td>
              <td>Changed files, dirs, symlinks, deletions; env and labels</td>
              <td>The same VM&apos;s dirty memory on disk</td>
              <td>Full memory, disk and processes as a new template</td>
            </tr>
            <tr>
              <td>Size</td>
              <td>Kilobytes to a few MB of file content</td>
              <td>Same sandbox&apos;s memory footprint</td>
              <td>Hundreds of MB (a full memory image)</td>
            </tr>
            <tr>
              <td>Processes</td>
              <td>Not kept</td>
              <td>Kept; next call resumes them</td>
              <td>Kept in the new template</td>
            </tr>
            <tr>
              <td>Where it goes</td>
              <td>Portable: restore onto a new sandbox from the same base</td>
              <td>Same sandbox only</td>
              <td>
                New template; <code>create(&#123; template &#125;)</code> starts copies
              </td>
            </tr>
          </tbody>
        </table>
        <p>
          Use a <strong>checkpoint</strong> when the agent&apos;s durable state is on disk (workspace, venv, edits) and you want a cheap branch point or to move that state to another sandbox.
          Use <strong>pause</strong> between agent turns on the same sandbox when you need memory and processes intact with no CPU cost.
          Use a <strong>snapshot</strong> when you need a full fork that keeps running processes (servers, browsers, warmed caches in memory).
        </p>

        <h2 id="how">How it works</h2>
        <p>
          At template build (and when you snapshot), Jasmine writes a per-path ctime manifest for the root filesystem. A checkpoint walks the tree again: new paths or paths whose ctime differs from the
          manifest are captured (files, directories, symlinks); paths present in the manifest but gone now become deletions. Env and labels from the source sandbox are stored with the checkpoint.{" "}
          <code>.jasmine</code>, other mounts, sockets, FIFOs and device nodes are skipped. Running processes are not captured.
        </p>

        <h2 id="sdk">SDK</h2>
        <Code lang="typescript">{`
import { Jasmine } from "jasmine-sdk";
const jasmine = new Jasmine();

const sbx = await jasmine.create();
await sbx.files.write("/work/main.py", "print('hi')");
const ck = await sbx.checkpoint();
// { id: "ckpt_…", base: "default", bytes, files, dirs, symlinks, deleted, … }

const again = await jasmine.restore(ck.id);   // fresh sandbox + diff applied
console.log((await again.exec("python3 /work/main.py")).stdout);

await jasmine.deleteCheckpoint(ck.id);
await sbx.delete();
await again.delete();
`}</Code>
        <Code lang="python">{`
from jasmine_sdk import Jasmine
jasmine = Jasmine()

with jasmine.create() as sbx:
    sbx.write_file("/work/main.py", "print('hi')")
    ck = sbx.checkpoint()

again = jasmine.restore(ck["id"])
print(again.exec("python3 /work/main.py").stdout)
jasmine.delete_checkpoint(ck["id"])
again.delete()
`}</Code>

        <h2 id="caveats">Limits and caveats</h2>
        <ul>
          <li>
            <strong>Processes are not restored</strong> — only the filesystem (and the checkpoint&apos;s env / labels, unless you override them on restore).
          </li>
          <li>
            <strong>Old templates need a rebuild.</strong> Templates built before checkpoints existed have no manifest. Capture fails with HTTP{" "}
            <code>409</code> and the message{" "}
            <code>this sandbox&apos;s template was built before checkpoints existed; rebuild it to enable checkpoints</code> (the guest agent exits{" "}
            <code>3</code>).
          </li>
          <li>
            <strong>Same base required.</strong> Restore creates a sandbox from the checkpoint&apos;s <code>base</code> template and replays the diff; that template must still exist.
          </li>
          <li>
            <strong>Cloud limits</strong> (per account): 50 checkpoints on trial, 500 after a top-up. Hitting the cap returns{" "}
            <code>429</code> with <code>limit of N checkpoints reached; delete one</code>. Checkpoints are scoped to the owning account.
          </li>
        </ul>
        <Callout>
          Full HTTP routes and response shapes: <a href="/docs/api#checkpoints">HTTP API → Checkpoints</a>. Method table:{" "}
          <a href="/docs/sdk">SDKs</a>.
        </Callout>
      </Prose>
    </>
  );
}
