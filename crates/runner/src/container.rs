//! Only immutable Docker IDs are ever used to stop or remove an instance.
use super::{
    Result,
    worktree::{self, Tree},
};
use clade_engine::device::{Grant, Mode, Tool};
use std::{process::Stdio, time::Duration};
use tokio::{
    process::{Child, Command},
    time::timeout,
};

pub struct Container {
    host: String,
    id: String,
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
        };
        if let Err(e) = output(docker(host).args(["start", &instance.id])).await {
            instance.close().await?;
            return Err(e);
        }
        Ok(instance)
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
        let old = Container::launch(&tree, &g, &host, None).await.unwrap();
        g.fence.instance = "new".to_string().try_into().unwrap();
        let new = Container::launch(&tree, &g, &host, None).await.unwrap();
        let client = crate::Client::new(1, "0".repeat(64)).unwrap();
        let expired = client
            .supervise(&old, &g, tokio::time::Instant::now())
            .await;
        let checked=old.exec(&["node","-e",r#"const fs=require('fs');if(fs.existsSync('/work/.git')||fs.existsSync('/var/run/docker.sock')||process.env.CLADE_PG_PASSWORD)process.exit(2);try{fs.writeFileSync('target.json','denied');process.exit(1)}catch(e){if(!['EROFS','EACCES','EPERM'].includes(e.code))process.exit(3)}"#]).unwrap().wait().await.unwrap();
        old.close().await.unwrap();
        let alive = new
            .exec(&["node", "-e", "process.exit(0)"])
            .unwrap()
            .wait()
            .await
            .unwrap();
        new.close().await.unwrap();
        assert!(checked.success());
        assert!(alive.success());
        assert_eq!(expired, Err("timeout"));
        assert_eq!(std::fs::read_to_string(tree.file).unwrap(), "{}");
    }
}
