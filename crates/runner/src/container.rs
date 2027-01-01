//! Only immutable Docker IDs are ever used to stop or remove an instance.
use super::{
    Result,
    worktree::{self, Tree},
};
use clade_engine::device::{Grant, Mode, Tool};
use clade_engine::project::processor::Recipe;
use std::{process::Stdio, time::Duration};
use tokio::{
    process::{Child, Command},
    time::timeout,
};

pub struct Container {
    host: String,
    id: String,
    compiler: Option<Recipe>,
}

fn hex(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn docker(host: &str) -> Command {
    let mut cmd = Command::new("docker");
    cmd.args(["--host", host])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("CLADE_") {
            cmd.env_remove(name);
        }
    }
    cmd
}

async fn output(cmd: &mut Command) -> Result<String> {
    let out = timeout(Duration::from_secs(12), cmd.output())
        .await
        .map_err(|_| "docker_timeout")?
        .map_err(|_| "docker_unavailable")?;
    if !out.status.success() {
        return Err("docker_failed");
    }
    Ok(String::from_utf8(out.stdout)
        .map_err(|_| "docker_invalid")?
        .trim()
        .into())
}

impl Container {
    pub(super) fn require_pool(recipe: Recipe, image: &str) -> Result<()> {
        if recipe.pooled() && std::env::var("CLADE_RUST_POOL_IMAGE").as_deref() != Ok(image) {
            return Err("pool_not_registered");
        }
        Ok(())
    }
    pub async fn launch(tree: &Tree, g: &Grant, host: &str, network: Option<&str>) -> Result<Self> {
        if !(host.starts_with("npipe:////./pipe/") || host.starts_with("unix:///")) {
            return Err("local_docker_required");
        }
        let net = if g.capability.tool == Tool::Codex {
            let id = network.filter(|v| hex(v)).ok_or("model_network_required")?;
            if output(docker(host).args(["network", "inspect", "--format", "{{.Internal}}", id]))
                .await?
                != "true"
            {
                return Err("isolated_network_required");
            }
            id
        } else {
            "none"
        };
        let ext = tree
            .file
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .ok_or("invalid_extension")?;
        let mount = format!(
            "type=bind,src={},dst=/work/target.{}{}",
            worktree::mount(&tree.file)?,
            ext,
            if g.capability.mode == Mode::Review {
                ",readonly"
            } else {
                ""
            }
        );
        let ttl = (g.remaining_ms / 1000).clamp(1, 3600).to_string();
        let id = output(docker(host).args([
            "create",
            "--init",
            "--pull=never",
            "--read-only",
            "--network",
            net,
            "--security-opt",
            "no-new-privileges",
            "--cap-drop",
            "ALL",
            "--pids-limit",
            "96",
            "--cpus",
            "1",
            "--memory",
            "768m",
            "--tmpfs",
            "/state:uid=1000,gid=1000,size=96m",
            "--tmpfs",
            "/tmp:uid=1000,gid=1000,size=64m",
            "--env",
            "CODEX_HOME=/state",
            "--mount",
            &mount,
            "--label",
            &format!("clade.instance={}", g.fence.instance.as_str()),
            "clade-executor:0.180.0",
            "sleep",
            &ttl,
        ]))
        .await?;
        if !hex(&id) {
            return Err("docker_invalid");
        }
        let instance = Self {
            host: host.into(),
            id,
            compiler: None,
        };
        if let Err(e) = output(docker(host).args(["start", &instance.id])).await {
            instance.close().await?;
            return Err(e);
        }
        Ok(instance)
    }
    /// An approved image ID, not a repository command. No Docker socket,
    /// credentials, network, writable checkout or model-to-test channel.
    pub(super) async fn isolated(
        host: &str,
        image: &str,
        instance: &str,
        directory: Option<&std::path::Path>,
        until: std::time::Instant,
    ) -> Result<Self> {
        Self::launch_isolated(host, image, instance, directory, until, None).await
    }
    pub(super) async fn launch_isolated(
        host: &str,
        image: &str,
        instance: &str,
        directory: Option<&std::path::Path>,
        until: std::time::Instant,
        compiler: Option<Recipe>,
    ) -> Result<Self> {
        if !(host.starts_with("npipe:////./pipe/") || host.starts_with("unix:///")) || !hex(image) {
            return Err("invalid_executor");
        }
        let pooled = compiler.is_some_and(Recipe::pooled);
        if let Some(recipe) = compiler {
            Self::require_pool(recipe, image)?;
        }
        let image = format!("sha256:{image}");
        let mut command = docker(host);
        command.args([
            "create",
            "--pull=never",
            if pooled { "--init=false" } else { "--init" },
            "--read-only",
            "--network=none",
            "--rm",
            "--no-healthcheck",
            "--label",
            "clade.owner=candidate-v1",
            if pooled {
                "--user=1001:1001"
            } else {
                "--user=1000:1000"
            },
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit=96",
            if pooled { "--cpus=2" } else { "--cpus=1" },
            if pooled {
                "--memory=4096m"
            } else {
                "--memory=768m"
            },
            if pooled {
                "--tmpfs=/tmp:uid=1000,gid=1000,size=2048m,exec,nosuid,nodev"
            } else if compiler.is_some() {
                "--tmpfs=/tmp:uid=1000,gid=1000,size=64m,exec,nosuid,nodev"
            } else {
                "--tmpfs=/tmp:uid=1000,gid=1000,size=64m"
            },
            "--workdir=/work",
            "--label",
            &format!("clade.instance={instance}"),
            if pooled {
                "--entrypoint=/opt/clade/guard"
            } else {
                "--entrypoint=/bin/sleep"
            },
        ]);
        if let Some(dir) = directory {
            command.args([
                "--mount",
                &format!("type=bind,src={},dst=/work,readonly", worktree::mount(dir)?),
            ]);
        }
        // Reserve creation time and refuse to start late. Even if the host
        // dies, the independent PID 1 timer and Docker auto-removal remain.
        let seconds = until
            .saturating_duration_since(std::time::Instant::now())
            .as_secs()
            .saturating_sub(4)
            .min(if pooled { 90 } else { 25 });
        if seconds == 0 {
            return Err("timeout");
        }
        let id = output(command.args([&image, &seconds.to_string()])).await?;
        if !hex(&id) {
            return Err("docker_invalid");
        }
        let container = Self {
            host: host.into(),
            id,
            compiler,
        };
        let start = async {
            let identity = output(docker(host).args([
                "inspect",
                "--type",
                "container",
                "--format",
                "{{.Image}} {{json .Mounts}}",
                &container.id,
            ]))
            .await?;
            let (actual, raw) = identity.split_once(' ').ok_or("unsafe_mount")?;
            let mounts: Vec<serde_json::Value> =
                serde_json::from_str(raw).map_err(|_| "unsafe_mount")?;
            let mut checkout = false;
            for m in mounts {
                if m["Type"] == "tmpfs" && m["Destination"] == "/tmp" {
                    continue;
                }
                if m["Type"] != "bind"
                    || m["Destination"] != "/work"
                    || m["RW"] != false
                    || checkout
                {
                    return Err("unsafe_mount");
                }
                checkout = true;
            }
            if actual != image || checkout != directory.is_some() {
                return Err("unsafe_mount");
            }
            let cutoff = until - Duration::from_secs(seconds);
            tokio::time::timeout_at(
                cutoff.into(),
                output(docker(host).args(["start", &container.id])),
            )
            .await
            .map_err(|_| "timeout")??;
            Ok(())
        }
        .await;
        if let Err(e) = start {
            container.close().await?;
            return Err(e);
        }
        Ok(container)
    }
    /// Manual crash recovery between create and start. Never force removal:
    /// a concurrent start or an uncertain identity must leave the object alone.
    pub(super) async fn discard_created(host: &str, instance: &str, id: &str) -> Result<()> {
        if !(host.starts_with("npipe:////./pipe/") || host.starts_with("unix:///"))
            || !hex(id)
            || uuid::Uuid::parse_str(instance)
                .map_err(|_| "invalid_instance")?
                .to_string()
                != instance
        {
            return Err("invalid_instance");
        }
        let value=output(docker(host).args(["inspect","--type","container","--format",r#"{{.Id}} {{.State.Status}} {{index .Config.Labels "clade.owner"}} {{index .Config.Labels "clade.instance"}}"#,id])).await?;
        if value != format!("{id} created candidate-v1 {instance}") {
            return Err("not_owned");
        }
        output(docker(host).args(["rm", id])).await?;
        Ok(())
    }
    pub(super) fn process(&self, args: &[&str]) -> Result<Child> {
        let mut cmd = docker(&self.host);
        cmd.args([
            "exec",
            "--user=1000:1000",
            "-i",
            &self.id,
            "/usr/bin/env",
            "-i",
        ]);
        for pair in self.compiler.ok_or("test_denied")?.environment() {
            cmd.arg(pair);
        }
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "executor_spawn")
    }
    pub(super) async fn pulse(&self, until: std::time::Instant) -> Result<()> {
        if self.compiler.is_some_and(Recipe::pooled) {
            // Include the bounded Docker round trip, even on the final
            // heartbeat where the 90s progress deadline limits the lease.
            let remaining = until.saturating_duration_since(std::time::Instant::now());
            let seconds = remaining.as_secs().saturating_sub(3).min(14);
            if seconds == 0 {
                return Err("timeout");
            }
            timeout(
                Duration::from_secs(3),
                output(docker(&self.host).args([
                    "exec",
                    "--user=1001:1001",
                    &self.id,
                    "/opt/clade/guard",
                    &seconds.to_string(),
                ])),
            )
            .await
            .map_err(|_| "timeout")??;
        }
        Ok(())
    }
    pub(super) fn identity(&self) -> &str {
        &self.id
    }
    pub fn exec(&self, args: &[&str]) -> Result<Child> {
        docker(&self.host)
            .args(["exec", "-i", &self.id])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "executor_spawn")
    }
    pub async fn close(&self) -> Result<()> {
        output(docker(&self.host).args(["rm", "--force", &self.id])).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    #[cfg(feature = "processor-lab")]
    #[tokio::test]
    #[ignore = "dedicated registered Rust pool; wait for PID 1 without host renewals"]
    async fn compiler_stops_after_lost_lease() {
        let endpoint = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
        let image = std::env::var("CLADE_RUST_POOL_IMAGE").unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let instance = uuid::Uuid::new_v4().to_string();
        let until = std::time::Instant::now() + Duration::from_secs(90);
        let c = Container::launch_isolated(
            &endpoint,
            &image,
            &instance,
            Some(tmp.path()),
            until,
            Some(Recipe::RustCliPool),
        )
        .await
        .unwrap();
        let check = async || {
            output(docker(&endpoint).args([
                "ps",
                "--no-trunc",
                "-aq",
                "--filter",
                &format!("id={}", c.id),
            ]))
            .await
            .unwrap()
        };
        let result = async {
            assert_eq!(check().await, c.id);
            c.pulse(std::time::Instant::now() + Duration::from_secs(11))
                .await?;
            tokio::time::sleep(Duration::from_secs(10)).await;
            Ok::<_, &'static str>(check().await.is_empty())
        }
        .await;
        if result != Ok(true) {
            c.close().await.unwrap();
        }
        assert_eq!(result, Ok(true));
    }

    async fn concurrent_check(old: &Container, new: &Container, instance: &str) -> Result<()> {
        // Keep the same writer process alive across the old instance's cleanup.
        let mut writer = new.exec(&[
            "node",
            "-e",
            r#"
            const fs=require('node:fs');
            fs.writeFileSync('target.json','before');
            process.stdout.write('ready');
            process.stdin.once('data',()=>{
                if(fs.readFileSync('target.json','utf8')!=='before')process.exit(4);
                fs.writeFileSync('target.json','after');
                process.exit(0);
            });
        "#,
        ])?;
        let mut ready = [0u8; 5];
        writer
            .stdout
            .as_mut()
            .ok_or("stdout")?
            .read_exact(&mut ready)
            .await
            .map_err(|_| "writer_not_ready")?;
        if &ready != b"ready" {
            return Err("writer_not_ready");
        }
        let label = output(docker(&old.host).args([
            "inspect",
            "--format",
            r#"{{index .Config.Labels "clade.instance"}}"#,
            &old.id,
        ]))
        .await?;
        if label != instance {
            return Err("wrong_instance");
        }
        let mut review=old.exec(&["node","-e",r#"
            const fs=require('node:fs');
            if(fs.existsSync('/work/.git')||fs.existsSync('/var/run/docker.sock')||process.env.CLADE_PG_PASSWORD)process.exit(2);
            if(fs.readFileSync('target.json','utf8')!=='{}')process.exit(3);
            const denied=[];
            for(const file of ['target.json','/work/.git','/work/extra']){
                try {fs.writeFileSync(file,'denied');process.exit(1);}
                catch(e){if(!['EROFS','EACCES','EPERM'].includes(e.code))process.exit(4);denied.push(file);}
            }
            console.log(JSON.stringify({instance:process.argv[1],denied}));
            setTimeout(()=>process.exit(5),30000);
        "#,&label])?;
        let mut line = String::new();
        BufReader::new(review.stdout.take().ok_or("stdout")?)
            .read_line(&mut line)
            .await
            .map_err(|_| "review_failed")?;
        let report: serde_json::Value =
            serde_json::from_str(&line).map_err(|_| "no_review_report")?;
        if report
            != json!({"instance":instance,"denied":["target.json","/work/.git","/work/extra"]})
        {
            return Err("review_isolation");
        }
        // The overdue old process must still be alive when cleanup starts.
        if timeout(Duration::from_millis(250), review.wait())
            .await
            .is_ok()
        {
            return Err("review_exited_early");
        }
        old.close().await?;
        review.wait().await.map_err(|_| "old_instance_alive")?;
        let remaining = output(docker(&old.host).args([
            "ps",
            "--all",
            "--quiet",
            "--no-trunc",
            "--filter",
            &format!("id={}", old.id),
        ]))
        .await?;
        if !remaining.is_empty() {
            return Err("old_container_not_removed");
        }
        writer
            .stdin
            .take()
            .ok_or("stdin")?
            .write_all(b"continue")
            .await
            .map_err(|_| "writer_gone")?;
        if !writer.wait().await.map_err(|_| "writer_failed")?.success() {
            return Err("writer_failed");
        }
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires isolated Compose executor image"]
    async fn read_only_and_late_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("sample.json");
        std::fs::write(&file, "{}").unwrap();
        let tree = Tree {
            dir: temp.path().into(),
            file,
            before: String::new(),
        };
        let host = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
        let mut g:Grant=serde_json::from_value(json!({
            "capability":{"repository":"fixture","pool":"A","tool":"prettier","mode":"review","model":"prettier-3.6.2","platform":"linux-amd64"},
            "fence":{"instance":"old","epoch":1,"run":"test"},"head":"h","base":"b","path":"sample.json","instruction":"test","remaining_ms":40000
        })).unwrap();
        let old_instance = uuid::Uuid::new_v4().to_string();
        g.fence.instance = old_instance.clone().try_into().unwrap();
        let old = Container::launch(&tree, &g, &host, None).await.unwrap();
        let client = crate::Client::new(1, "0".repeat(64)).unwrap();
        let expired = client
            .supervise(&old, &g, tokio::time::Instant::now())
            .await;
        g.fence.instance = uuid::Uuid::new_v4().to_string().try_into().unwrap();
        g.fence.epoch = 2;
        g.capability.mode = Mode::Edit;
        let file = temp.path().join("writer.json");
        std::fs::write(&file, "{}").unwrap();
        let writer = Tree {
            dir: temp.path().into(),
            file,
            before: String::new(),
        };
        let new = match Container::launch(&writer, &g, &host, None).await {
            Ok(new) => new,
            Err(e) => {
                old.close().await.unwrap();
                panic!("{e}");
            }
        };
        let result = timeout(
            Duration::from_secs(25),
            concurrent_check(&old, &new, &old_instance),
        )
        .await;
        if !matches!(result, Ok(Ok(()))) {
            let _ = old.close().await;
        }
        new.close().await.unwrap();
        result.unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(writer.file).unwrap(), "after");
        assert_eq!(expired, Err("timeout"));
        assert_eq!(std::fs::read_to_string(tree.file).unwrap(), "{}");
    }
}
