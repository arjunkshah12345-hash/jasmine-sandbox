"use client";

import { useCallback, useEffect, useState } from "react";
import type { User } from "firebase/auth";
import { Card } from "@/components/site2/bits";
import { StatusDot } from "@/components/asciicn/status-dot";
import { CLOUD_API } from "./cloud";

type Sandbox = { id: string; template: string; state?: "running" | "paused"; created_unix: number; labels: Record<string, string>; key?: string };
type Checkpoint = {
  id: string;
  sandbox: string;
  base: string;
  created_unix: number;
  bytes: number;
  files: number;
  dirs: number;
  symlinks: number;
  deleted: number;
  capture_ms: number;
};

export function bytes(n: number) {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[i]}`;
}

export function ago(unix: number, now = Date.now() / 1000) {
  const s = Math.max(0, Math.round(now - unix));
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
  return `${Math.floor(s / 86400)}d ago`;
}

const short = (id: string) => (id.length > 14 ? `${id.slice(0, 9)}…${id.slice(-4)}` : id);

function useConsole(user: User) {
  return useCallback(
    async (method: string, path: string, body?: unknown) => {
      const r = await fetch(`${CLOUD_API}/console/${path}`, {
        method,
        headers: { authorization: `Bearer ${await user.getIdToken()}`, ...(body ? { "content-type": "application/json" } : {}) },
        body: body ? JSON.stringify(body) : undefined,
      });
      const text = await r.text();
      const data = text ? JSON.parse(text) : undefined;
      if (!r.ok) throw new Error(data?.error ?? `request failed (${r.status})`);
      return data;
    },
    [user],
  );
}

/** Running sandboxes and their diff checkpoints: checkpoint, restore onto a fresh sandbox, delete. */
export function CheckpointsPanel({ user }: { user: User }) {
  const call = useConsole(user);
  const [sandboxes, setSandboxes] = useState<Sandbox[] | null>(null);
  const [checkpoints, setCheckpoints] = useState<Checkpoint[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");

  const refresh = useCallback(async () => {
    try {
      const [s, c] = await Promise.all([call("GET", "sandboxes"), call("GET", "checkpoints")]);
      setSandboxes(s);
      setCheckpoints(c);
    } catch (e) {
      setError(e instanceof Error ? e.message : "Couldn't load sandboxes.");
      setSandboxes((x) => x ?? []);
      setCheckpoints((x) => x ?? []);
    }
  }, [call]);

  useEffect(() => {
    refresh();
    const t = setInterval(() => document.visibilityState === "visible" && refresh(), 10_000);
    return () => clearInterval(t);
  }, [refresh]);

  async function act(tag: string, fn: () => Promise<string | void>) {
    setBusy(tag);
    setError("");
    setNote("");
    try {
      const msg = await fn();
      if (msg) setNote(msg);
      await refresh();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Something went wrong. Try again.");
    } finally {
      setBusy(null);
    }
  }

  const checkpoint = (s: Sandbox) =>
    act(`ck:${s.id}`, async () => {
      const c: Checkpoint = await call("POST", `sandboxes/${s.id}/checkpoint`);
      return `Saved ${short(c.id)}: ${c.files.toLocaleString()} changed files, ${bytes(c.bytes)}, in ${Math.round(c.capture_ms)} ms.`;
    });
  const restore = (c: Checkpoint) =>
    act(`rs:${c.id}`, async () => {
      const s: Sandbox & { timings?: { restore_total_ms?: number } } = await call("POST", `checkpoints/${c.id}/restore`, {});
      const ms = s.timings?.restore_total_ms;
      return `Restored into ${s.id}${ms ? ` in ${Math.round(ms)} ms` : ""}.`;
    });
  const removeCheckpoint = (c: Checkpoint) => act(`rm:${c.id}`, () => call("DELETE", `checkpoints/${c.id}`));
  const removeSandbox = (s: Sandbox) => {
    if (!window.confirm(`Delete sandbox ${s.id}? Its checkpoints are kept.`)) return;
    act(`del:${s.id}`, () => call("DELETE", `sandboxes/${s.id}`));
  };

  const btn =
    "rounded-lg border border-white/15 px-3 py-1.5 font-mono text-xs text-white transition hover:border-[var(--leaf)]/60 hover:bg-[var(--leaf)]/10 disabled:cursor-not-allowed disabled:opacity-40";
  const quiet = "rounded-lg px-2 py-1.5 font-mono text-xs text-zinc-500 transition hover:text-[var(--bud)] disabled:opacity-40";

  return (
    <div id="checkpoints" className="scroll-mt-20">
      <Card className="p-6">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div>
            <h2 className="text-lg font-medium text-white">Sandboxes &amp; checkpoints</h2>
            <p className="mt-1 max-w-2xl text-sm text-zinc-500">
              A checkpoint saves only the files a sandbox changed since its template, usually kilobytes instead of a memory image. Restore starts a
              fresh sandbox with those changes replayed. Running processes are not kept; use a snapshot for those.
            </p>
          </div>
          <button type="button" onClick={() => act("refresh", refresh)} disabled={busy !== null} className={btn}>
            {busy === "refresh" ? "Refreshing…" : "Refresh"}
          </button>
        </div>

        <div aria-live="polite">
          {note && <p className="mt-4 rounded-lg border border-[var(--leaf)]/30 bg-[var(--leaf)]/10 px-4 py-3 text-sm text-[var(--leaf)]">{note}</p>}
          {error && (
            <p role="alert" className="mt-4 rounded-lg border border-[var(--bud)]/30 bg-[var(--bud)]/10 px-4 py-3 text-sm text-[var(--bud)]">
              {error}
            </p>
          )}
        </div>

        <h3 className="mt-6 text-sm text-zinc-400">Sandboxes</h3>
        <div className="mt-2 overflow-x-auto rounded-xl border border-white/10">
          <table className="w-full min-w-[560px] text-left text-sm">
            <thead className="bg-white/[0.03] text-xs text-zinc-500">
              <tr>
                <th className="px-4 py-2 font-normal">Sandbox</th>
                <th className="px-4 py-2 font-normal">Template</th>
                <th className="px-4 py-2 font-normal">State</th>
                <th className="px-4 py-2 font-normal">Started</th>
                <th className="px-4 py-2" />
              </tr>
            </thead>
            <tbody className="divide-y divide-white/[0.06]">
              {sandboxes === null && (
                <tr>
                  <td colSpan={5} className="px-4 py-6 text-center text-zinc-500">
                    <StatusDot status="busy" /> <span className="ml-2">Loading…</span>
                  </td>
                </tr>
              )}
              {sandboxes?.length === 0 && (
                <tr>
                  <td colSpan={5} className="px-4 py-6 text-center text-zinc-500">
                    No sandboxes yet. Start one with the SDK or <code className="text-zinc-300">POST /v1/sandboxes</code>.
                  </td>
                </tr>
              )}
              {sandboxes?.map((s) => (
                <tr key={s.id}>
                  <td className="px-4 py-3 font-mono text-zinc-200" title={s.id}>
                    {s.key ?? short(s.id)}
                  </td>
                  <td className="px-4 py-3 font-mono text-zinc-400">{s.template}</td>
                  <td className="px-4 py-3 text-zinc-400">
                    <StatusDot status={s.state === "paused" ? "offline" : "online"} /> <span className="ml-1.5">{s.state ?? "running"}</span>
                  </td>
                  <td className="px-4 py-3 tabular-nums text-zinc-500">{ago(s.created_unix)}</td>
                  <td className="px-4 py-3 text-right whitespace-nowrap">
                    <button type="button" className={btn} disabled={busy !== null} onClick={() => checkpoint(s)}>
                      {busy === `ck:${s.id}` ? "Saving…" : "Checkpoint"}
                    </button>
                    <button type="button" className={quiet} disabled={busy !== null} onClick={() => removeSandbox(s)} aria-label={`Delete ${s.id}`}>
                      Delete
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <h3 className="mt-6 text-sm text-zinc-400">Checkpoints</h3>
        <div className="mt-2 overflow-x-auto rounded-xl border border-white/10">
          <table className="w-full min-w-[640px] text-left text-sm">
            <thead className="bg-white/[0.03] text-xs text-zinc-500">
              <tr>
                <th className="px-4 py-2 font-normal">Checkpoint</th>
                <th className="px-4 py-2 font-normal">From</th>
                <th className="px-4 py-2 text-right font-normal">Size</th>
                <th className="px-4 py-2 text-right font-normal">Changed</th>
                <th className="px-4 py-2 font-normal">Taken</th>
                <th className="px-4 py-2" />
              </tr>
            </thead>
            <tbody className="divide-y divide-white/[0.06]">
              {checkpoints?.length === 0 && (
                <tr>
                  <td colSpan={6} className="px-4 py-6 text-center text-zinc-500">
                    No checkpoints. Press <span className="text-zinc-300">Checkpoint</span> on a sandbox, or call <code className="text-zinc-300">sandbox.checkpoint()</code>.
                  </td>
                </tr>
              )}
              {checkpoints?.map((c) => (
                <tr key={c.id}>
                  <td className="px-4 py-3 font-mono text-zinc-200" title={c.id}>
                    {short(c.id)}
                  </td>
                  <td className="px-4 py-3 font-mono text-zinc-500" title={`${c.sandbox} on ${c.base}`}>
                    {short(c.sandbox)} <span className="text-zinc-600">· {c.base}</span>
                  </td>
                  <td className="px-4 py-3 text-right font-mono tabular-nums text-white">{bytes(c.bytes)}</td>
                  <td className="px-4 py-3 text-right tabular-nums text-zinc-400" title={`${c.files} files, ${c.dirs} dirs, ${c.symlinks} symlinks, ${c.deleted} deleted`}>
                    {c.files.toLocaleString()} files{c.deleted ? <span className="text-zinc-600"> · −{c.deleted.toLocaleString()}</span> : null}
                  </td>
                  <td className="px-4 py-3 tabular-nums text-zinc-500">{ago(c.created_unix)}</td>
                  <td className="px-4 py-3 text-right whitespace-nowrap">
                    <button type="button" className={btn} disabled={busy !== null} onClick={() => restore(c)}>
                      {busy === `rs:${c.id}` ? "Restoring…" : "Restore"}
                    </button>
                    <button type="button" className={quiet} disabled={busy !== null} onClick={() => removeCheckpoint(c)} aria-label={`Delete ${c.id}`}>
                      Delete
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <pre className="mt-6 overflow-x-auto rounded-lg border border-white/10 bg-black/50 p-3 font-mono text-[12.5px] leading-relaxed text-zinc-300">
          {`const ck = await sandbox.checkpoint();      // files changed since the template\nconst copy = await jasmine.restore(ck.id);  // fresh sandbox, same files`}
        </pre>
      </Card>
    </div>
  );
}
