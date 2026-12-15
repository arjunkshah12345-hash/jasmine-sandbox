# jasmine-sdk (Python)

Thin client for the Jasmine sandbox HTTP API. Standard library only.

```python
from jasmine_sdk import Jasmine

with Jasmine().create() as sbx:
    print(sbx.exec("python3 -c 'print(6*7)'").stdout)
```

Reads `JASMINE_URL` (default `http://127.0.0.1:7171`) and `JASMINE_API_KEY`. Docs: https://tryjasmine.dev/docs/sdk/

## Diff checkpoints

A checkpoint saves only the files the sandbox changed since its template (kilobytes), plus env and labels — not memory or running processes. Restore replays that diff onto a fresh sandbox from the same base. Prefer `pause()` / `snapshot()` when you need processes kept; see https://tryjasmine.dev/docs/checkpoints/

```python
jasmine = Jasmine()
with jasmine.create() as sbx:
    sbx.write_file("/work/main.py", "print('hi')")
    ck = sbx.checkpoint()
    # dict: id, sandbox, base, created_unix, bytes, files, dirs,
    # symlinks, deleted, content_bytes, capture_ms, env, labels[, key]

again = jasmine.restore(ck["id"])  # optional env=, labels=, key=
print(again.exec("python3 /work/main.py").stdout)

jasmine.checkpoints(sandbox=sbx.id)
jasmine.checkpoint(ck["id"])
jasmine.delete_checkpoint(ck["id"])
again.delete()
```

Templates built before checkpoints existed return HTTP 409: rebuild the template.

## Other methods

`create`, `get`, `list`, `templates`, `build_template`, `exec`, `read_file` / `write_file`, `pause`, `resume`, `snapshot`, `preview_url`, `cdp_url`, `mount_s3`, `unmount`, `delete`.
