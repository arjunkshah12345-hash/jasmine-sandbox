//! Diff checkpoints (see crates/ckpt): a checkpoint is the files a sandbox
//! changed since its template was built, plus its env and labels. It is kilobytes,
//! not a memory image, and restores onto any fresh sandbox from the same base.
//! Running processes are not captured; use a snapshot for those.

use super::*;

const CKPT_OUT: &str = "/.jasmine/ckpt.out";
const CKPT_IN: &str = "/.jasmine/ckpt.in";
const ARCHIVE: &str = "diff.jck";
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointMeta {
    pub id: String,
    /// Sandbox it was taken from (may no longer exist).
    pub sandbox: String,
    /// Template the diff applies to.
    pub base: String,
    pub created_unix: u64,
    /// Size of the stored checkpoint, metadata included.
    pub bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub symlinks: u64,
    pub deleted: u64,
    pub content_bytes: u64,
    pub capture_ms: f64,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Sandbox owner key, if the sandbox had one (restores do not reuse it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

#[derive(Deserialize)]
struct CkptSummary {
    base: String,
    files: u64,
    dirs: u64,
    symlinks: u64,
    deleted: u64,
    content_bytes: u64,
}

#[derive(Serialize)]
pub struct RestoreTimings {
    #[serde(flatten)]
    pub create: CreateTimings,
    pub upload_ms: f64,
    pub apply_ms: f64,
}

fn agent_cmd(args: &[&str], timeout: Duration) -> jasmine_proto::ExecRequest {
    jasmine_proto::ExecRequest {
        argv: std::iter::once(AGENT_IN_GUEST).chain(args.iter().copied()).map(String::from).collect(),
        timeout_ms: Some(timeout.as_millis() as u64),
        ..Default::default()
    }
}

fn failed(what: &str, out: &crate::agent::ExecOutput) -> anyhow::Error {
    if out.exit_code == Some(3) {
        return anyhow::anyhow!("this sandbox's template was built before checkpoints existed; rebuild it to enable checkpoints");
    }
    let why = if out.timed_out { "timed out".to_string() } else { format!("exit {:?}", out.exit_code) };
    anyhow::anyhow!("{what} failed ({why}): {}{}", tail(&out.stderr), tail(&out.stdout))
}

/// Record the manifest a later capture diffs against, tagged with `base`.
pub(super) async fn write_manifest(agent: &AgentClient, base: &str) -> Result<()> {
    let out = agent.exec(agent_cmd(&["checkpoint", "manifest", base], CAPTURE_TIMEOUT), None).await?;
    if out.exit_code != Some(0) {
        return Err(failed("checkpoint manifest", &out));
    }
    Ok(())
}

impl Manager {
    fn checkpoint_dir(&self, id: &str) -> PathBuf {
        self.cfg.data.join("checkpoints").join(id)
    }

    pub async fn checkpoint(&self, id: &str) -> Result<CheckpointMeta> {
        let sbx = self.get(id).await.ok_or_else(|| anyhow::anyhow!("sandbox not found"))?;
        self.ensure_running(&sbx).await?;
        let t0 = Instant::now();
        let out = sbx.agent.exec(agent_cmd(&["checkpoint", "capture", CKPT_OUT], CAPTURE_TIMEOUT), None).await?;
        if out.exit_code != Some(0) {
            return Err(failed("checkpoint capture", &out));
        }
        let sum: CkptSummary = serde_json::from_str(out.stdout.trim()).context("parse capture summary")?;
        let data = sbx.agent.read_file(CKPT_OUT).await;
        let _ = sbx.agent.exec(agent_cmd(&["checkpoint", "drop", CKPT_OUT], Duration::from_secs(10)), None).await;
        let data = data?;
        let capture_ms = ms(t0.elapsed());

        let ck = format!("ckpt_{}", random_bytes(8).iter().map(|b| format!("{b:02x}")).collect::<String>());
        let dir = self.checkpoint_dir(&ck);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(ARCHIVE), &data)?;
        let meta = CheckpointMeta {
            id: ck,
            sandbox: id.into(),
            base: sum.base,
            created_unix: now_ns() / 1_000_000_000,
            bytes: data.len() as u64,
            files: sum.files,
            dirs: sum.dirs,
            symlinks: sum.symlinks,
            deleted: sum.deleted,
            content_bytes: sum.content_bytes,
            capture_ms,
            env: sbx.env.clone(),
            labels: sbx.labels.clone(),
            key: sbx.key.clone(),
        };
        std::fs::write(dir.join("meta.json"), serde_json::to_vec_pretty(&meta)?)?;
        tracing::info!(sandbox = id, checkpoint = %meta.id, bytes = meta.bytes, files = meta.files, "checkpoint in {capture_ms:.1}ms");
        Ok(meta)
    }

    pub fn get_checkpoint(&self, id: &str) -> Option<CheckpointMeta> {
        if !valid_name(id) {
            return None;
        }
        std::fs::read(self.checkpoint_dir(id).join("meta.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    pub fn checkpoint_archive(&self, id: &str) -> Option<Vec<u8>> {
        self.get_checkpoint(id)?;
        std::fs::read(self.checkpoint_dir(id).join(ARCHIVE)).ok()
    }

    /// Newest first, optionally only those taken from `sandbox`.
    pub fn checkpoints(&self, sandbox: Option<&str>) -> Vec<CheckpointMeta> {
        let mut v: Vec<CheckpointMeta> = std::fs::read_dir(self.cfg.data.join("checkpoints"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| self.get_checkpoint(e.file_name().to_str()?))
            .filter(|m| sandbox.is_none_or(|s| m.sandbox == s))
            .collect();
        v.sort_by(|a, b| b.created_unix.cmp(&a.created_unix).then_with(|| b.id.cmp(&a.id)));
        v
    }

    pub fn delete_checkpoint(&self, id: &str) -> bool {
        self.get_checkpoint(id).is_some() && std::fs::remove_dir_all(self.checkpoint_dir(id)).is_ok()
    }

    /// New sandbox from the checkpoint's base template, with the diff replayed onto
    /// it. `opts.env` / `opts.labels` default to the checkpoint's.
    pub async fn restore_checkpoint(&self, id: &str, mut opts: CreateOpts) -> Result<(Arc<Sandbox>, RestoreTimings)> {
        let meta = self.get_checkpoint(id).ok_or_else(|| anyhow::anyhow!("checkpoint not found"))?;
        let data = std::fs::read(self.checkpoint_dir(id).join(ARCHIVE)).context("read checkpoint")?;
        if opts.env.is_empty() {
            opts.env = meta.env.clone();
        }
        if opts.labels.is_empty() {
            opts.labels = meta.labels.clone();
        }
        // The checkpoint applies to the exact base it was diffed against, at its size.
        opts.cpu = None;
        opts.memory_mib = None;
        let (sbx, create) = self.create(&meta.base, opts).await.map_err(|e| {
            if format!("{e:#}").contains("not found") {
                anyhow::anyhow!("base template {:?} of this checkpoint not found", meta.base)
            } else {
                e
            }
        })?;
        let res: Result<(f64, f64)> = async {
            let t = Instant::now();
            sbx.agent.write_file(CKPT_IN, 0o600, &data).await?;
            let upload_ms = ms(t.elapsed());
            let t = Instant::now();
            let out = sbx.agent.exec(agent_cmd(&["checkpoint", "apply", CKPT_IN], CAPTURE_TIMEOUT), None).await?;
            let _ = sbx.agent.exec(agent_cmd(&["checkpoint", "drop", CKPT_IN], Duration::from_secs(10)), None).await;
            if out.exit_code != Some(0) {
                return Err(failed("checkpoint apply", &out));
            }
            Ok((upload_ms, ms(t.elapsed())))
        }
        .await;
        match res {
            Ok((upload_ms, apply_ms)) => Ok((sbx, RestoreTimings { create, upload_ms, apply_ms })),
            Err(e) => {
                self.delete(&sbx.id).await;
                Err(e)
            }
        }
    }
}
