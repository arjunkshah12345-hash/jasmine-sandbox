# jasmine-sdk (TypeScript)

Thin client for the Jasmine sandbox HTTP API. Zero dependencies.

```ts
import { Jasmine } from "jasmine-sdk";

await using sbx = await new Jasmine().create();
console.log((await sbx.exec("python3 -c 'print(6*7)'")).stdout);
```

Reads `JASMINE_URL` (default `http://127.0.0.1:7171`) and `JASMINE_API_KEY`. Docs: https://tryjasmine.dev/docs/sdk/

## Diff checkpoints

A checkpoint saves only the files the sandbox changed since its template (kilobytes), plus env and labels — not memory or running processes. Restore replays that diff onto a fresh sandbox from the same base. Prefer `pause()` / `snapshot()` when you need processes kept; see https://tryjasmine.dev/docs/checkpoints/

```ts
const jasmine = new Jasmine();
const sbx = await jasmine.create();
await sbx.files.write("/work/main.py", "print('hi')");

const ck = await sbx.checkpoint();
// CheckpointInfo: id, sandbox, base, created_unix, bytes, files, dirs,
// symlinks, deleted, content_bytes, capture_ms, env, labels

const again = await jasmine.restore(ck.id); // optional { env, labels, key }
console.log((await again.exec("python3 /work/main.py")).stdout);

await jasmine.checkpoints({ sandbox: sbx.id });
await jasmine.checkpoint(ck.id);
await jasmine.deleteCheckpoint(ck.id);
```

Templates built before checkpoints existed return HTTP 409: rebuild the template.

## Other methods

`create`, `get`, `list`, `templates`, `buildTemplate`, `exec`, `files.read` / `write`, `pause`, `resume`, `snapshot`, `previewUrl`, `cdpUrl`, `mountS3`, `unmount`, `delete`.
