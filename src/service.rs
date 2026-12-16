use crate::{
    catalog::{self, Entry},
    config::Config,
    db::Db,
    preferences::Preferences,
    runtime::{self, Host, JobSpec},
};
use anyhow::{bail, Context, Result};
use fs2::FileExt;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const ACTIVE_JOBS: &str = "SELECT id, state, pane, label, kind, created FROM jobs
    WHERE state IN ('starting','running','unknown')";

fn active_job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id":row.get::<_, String>(0)?,
        "state":row.get::<_, String>(1)?,
        "pane":row.get::<_, Option<String>>(2)?,
        "label":row.get::<_, String>(3)?,
        "kind":row.get::<_, String>(4)?,
        "created":row.get::<_, String>(5)?,
        "ended":null, "code":null, "acknowledged_at":null,
    }))
}

fn active_jobs(db: &Db) -> Result<Vec<Value>> {
    let mut statement = db.0.prepare(ACTIVE_JOBS)?;
    let rows = statement.query_map([], active_job_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn find_active_job(db: &Db, id: &str) -> Result<Option<Value>> {
    Ok(db
        .0
        .query_row(&format!("{ACTIVE_JOBS} AND id=?1"), [id], active_job_row)
        .optional()?)
}

/// What an operator must have verified before closing a job that predates the
/// execution lease. The service cannot prove these for such a job.
const LEGACY_CHECKS: [&str; 3] = ["runner", "children", "target"];

struct Reconciliation {
    detail: String,
    legacy: bool,
}

fn load_spec(path: &Path) -> Result<Option<JobSpec>> {
    runtime::read_job_file(path)?
        .map(|text| serde_json::from_str(&text).context("Auftragsdatei unlesbar"))
        .transpose()
}

fn job_result(path: &Path) -> Result<Option<i32>> {
    Ok(runtime::read_job_file(&path.with_extension("result"))?.and_then(|text| text.parse().ok()))
}

fn handoff_expired(path: &Path) -> Result<bool> {
    Ok(fs::metadata(path.with_extension("execution.lock"))?
        .modified()?
        .elapsed()?
        >= Duration::from_secs(15))
}

fn resources_conflict(held: &[String], requested: &[String]) -> bool {
    held.iter().any(|a| {
        requested
            .iter()
            .any(|b| a == "project" || b == "project" || a == b)
    })
}

fn control_limit(args: &[String]) -> Result<Option<&str>> {
    let mut limit = None;
    let mut scoped = false;
    let mut rest = args.iter().map(String::as_str);
    while let Some(arg) = rest.next() {
        let (value, split) = match arg {
            "--" => return Ok(None),
            "--limit" | "-l" => {
                let value = rest.next().context("Limitwert fehlt")?;
                (value, true)
            }
            _ => match arg.strip_prefix("--limit=").or_else(|| {
                arg.strip_prefix("-l")
                    .map(|value| value.strip_prefix('=').unwrap_or(value))
            }) {
                Some(value) => (value, false),
                None => continue,
            },
        };
        anyhow::ensure!(
            !value.is_empty() && !value.starts_with('-'),
            "Ungueltiger Limitwert"
        );
        anyhow::ensure!(
            limit.replace(value).is_none(),
            "Mehrere Limits sind nicht erlaubt"
        );
        // Only the established split spellings justify a host-only lock.
        // A controller may not honor an attached spelling.
        scoped = split;
    }
    Ok(limit.filter(|_| scoped))
}

fn compose_path(root: &Path, file: &str) -> Result<(String, PathBuf)> {
    let mut parts = Path::new(file).components();
    let Some(Component::Normal(host)) = parts.next() else {
        bail!("Hostpfad fehlt");
    };
    let host = host.to_str().context("Hostpfad")?;
    runtime::valid_object(host)?;
    anyhow::ensure!(
        parts.clone().next().is_some() && parts.all(|part| matches!(part, Component::Normal(_))),
        "Ungueltiger Composepfad"
    );
    let base = root.canonicalize()?;
    let path = base.join(file).canonicalize()?;
    anyhow::ensure!(
        path.starts_with(base.join(host)) && path.is_file(),
        "Datei ausserhalb Composequelle des Hosts"
    );
    Ok((host.to_string(), path))
}
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::Semaphore,
};

struct DockerSnapshot {
    value: Value,
    next: Instant,
    loading: bool,
}
pub struct State {
    pub cfg: Config,
    pub config_path: PathBuf,
    pub db: Arc<Mutex<Db>>,
    pub hosts: Mutex<Vec<Host>>,
    pub groups: Mutex<Vec<String>>,
    pub gate: tokio::sync::Mutex<()>,
    pub errors: Mutex<Vec<String>>,
    docker_cache: Mutex<HashMap<String, DockerSnapshot>>,
    docker_gate: Arc<Semaphore>,
    inventory_loaded: AtomicBool,
    discovering: AtomicBool,
    inventory_epoch: AtomicU64,
    inventory_error: Mutex<Option<String>>,
    inventory_gate: tokio::sync::Mutex<()>,
    preferences: Mutex<Preferences>,
    reconciliations: Mutex<HashMap<String, Reconciliation>>,
}
impl State {
    fn new(cfg: Config, config_path: PathBuf, db: Db, preferences: Preferences) -> Self {
        Self {
            cfg,
            config_path,
            db: Arc::new(Mutex::new(db)),
            hosts: Mutex::new(vec![]),
            groups: Mutex::new(vec![]),
            gate: tokio::sync::Mutex::new(()),
            errors: Mutex::new(vec![]),
            docker_cache: Mutex::new(HashMap::new()),
            docker_gate: Arc::new(Semaphore::new(16)),
            inventory_loaded: AtomicBool::new(false),
            discovering: AtomicBool::new(false),
            inventory_epoch: AtomicU64::new(0),
            inventory_error: Mutex::new(None),
            inventory_gate: tokio::sync::Mutex::new(()),
            preferences: Mutex::new(preferences),
            reconciliations: Mutex::new(HashMap::new()),
        }
    }

    async fn load_inventory(&self) -> Result<Value> {
        self.load_inventory_at(self.inventory_epoch.load(Ordering::SeqCst))
            .await
    }
    async fn load_inventory_at(&self, epoch: u64) -> Result<Value> {
        let _inventory_guard = self.inventory_gate.lock().await;
        if self.inventory_epoch.load(Ordering::SeqCst) != epoch {
            bail!("Veralteten Inventory-Ladeauftrag verworfen");
        }
        let mut config = self.cfg.clone();
        config.docker_group = self.preferences.lock().unwrap().docker_group.clone();
        let (hosts, groups) = runtime::inventory(&config).await?;
        let count = hosts.len();
        {
            let mut current = self.hosts.lock().unwrap();
            let mut cache = self.docker_cache.lock().unwrap();
            if self.inventory_epoch.load(Ordering::SeqCst) != epoch {
                bail!("Inventory-Ladevorgang nach Cacheleeren verworfen")
            };
            self.inventory_epoch.fetch_add(1, Ordering::SeqCst);
            *current = hosts;
            cache.clear();
            *self.groups.lock().unwrap() = groups;
            *self.inventory_error.lock().unwrap() = None;
            self.inventory_loaded.store(true, Ordering::SeqCst);
        }
        self.database(|db| {
            db.event(
                None,
                "inventory.refresh",
                "Inventory und Docker-Deploymentzuordnung aktualisiert",
            )
        })
        .await?;
        Ok(json!({"hosts":count}))
    }
    fn docker_hosts(&self) -> Value {
        let prefs = self.preferences.lock().unwrap().clone();
        let group = prefs.docker_group.clone();
        let hosts = self.hosts.lock().unwrap();
        let cache = self.docker_cache.lock().unwrap();
        let rows: Vec<Value> = hosts
            .iter()
            .filter(|h| h.docker_deployment)
            .map(|h| {
                let snapshot=cache.get(&h.name);
                let value=snapshot.map(|c|&c.value);
                json!({"host":h.name,"state":value.map(|v|v["state"].clone()).unwrap_or(json!("pending")),"at":value.map(|v|v["at"].clone()),"error":value.map(|v|v["error"].clone()),"containers":value.and_then(|v|v["rows"].as_array()).map(Vec::len),"loading":snapshot.is_some_and(|c|c.loading)})
            })
            .collect();
        json!({"hosts":rows,"discovering":self.discovering.load(Ordering::SeqCst),"inventory_loaded":self.inventory_loaded.load(Ordering::SeqCst),"error":self.inventory_error.lock().unwrap().clone(),"group":group,"group_present":self.groups.lock().unwrap().contains(&group),"poll_enabled":prefs.docker_poll_enabled})
    }
    fn poll_docker(self: &Arc<Self>) {
        let prefs = self.preferences.lock().unwrap().clone();
        if !prefs.docker_enabled || !prefs.docker_poll_enabled {
            return;
        }
        let hosts = self.hosts.lock().unwrap();
        let epoch = self.inventory_epoch.load(Ordering::SeqCst);
        let mut candidates: Vec<_> = hosts
            .iter()
            .filter(|h| h.docker_deployment)
            .cloned()
            .collect();
        {
            let cache = self.docker_cache.lock().unwrap();
            // Never-polled hosts first, then earliest due; large inventories cannot starve.
            candidates.sort_by_key(|h| cache.get(&h.name).map(|c| c.next));
        }
        for host in candidates {
            let mut cache = self.docker_cache.lock().unwrap();
            if cache
                .get(&host.name)
                .is_some_and(|c| c.loading || c.next > Instant::now())
            {
                continue;
            }
            if 16 - self.docker_gate.available_permits() >= prefs.docker_parallel {
                break;
            }
            let Ok(permit) = self.docker_gate.clone().try_acquire_owned() else {
                break;
            };
            let snapshot = cache
                .entry(host.name.clone())
                .or_insert_with(|| DockerSnapshot {
                    value: json!({"host":host.name,"state":"pending","rows":[]}),
                    next: Instant::now(),
                    loading: false,
                });
            snapshot.loading = true;
            drop(cache);
            let state = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let result = runtime::docker(&state.cfg, &host, false).await;
                let mut cache = state.docker_cache.lock().unwrap();
                if state.inventory_epoch.load(Ordering::SeqCst) != epoch {
                    return;
                }
                let Some(snapshot) = cache.get_mut(&host.name) else {
                    return;
                };
                snapshot.loading = false;
                snapshot.next = Instant::now()
                    + Duration::from_secs(state.preferences.lock().unwrap().docker_refresh_seconds);
                match result {
                    Ok(mut value) => {
                        value["state"] = json!("ready");
                        snapshot.value = value;
                    }
                    Err(error) => {
                        snapshot.value["state"] = json!("error");
                        snapshot.value["error"] = json!(error.to_string());
                    }
                }
            });
        }
    }
    fn clear_inventory(&self) {
        let mut hosts = self.hosts.lock().unwrap();
        let mut cache = self.docker_cache.lock().unwrap();
        self.inventory_epoch.fetch_add(1, Ordering::SeqCst);
        hosts.clear();
        cache.clear();
        self.groups.lock().unwrap().clear();
        self.inventory_loaded.store(false, Ordering::SeqCst);
        *self.inventory_error.lock().unwrap() = None;
    }
    fn settings(&self) -> Value {
        let prefs = self.preferences.lock().unwrap().clone();
        let count = self.hosts.lock().unwrap().len();
        json!({"values":prefs,"project":self.cfg.project,"preferences_file":self.cfg.state.join("preferences.json"),"inventory_loaded":self.inventory_loaded.load(Ordering::SeqCst),"host_count":count,"catalog_refresh_seconds":self.cfg.refresh_seconds})
    }
    async fn database<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Db) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = db.lock().map_err(|_| anyhow::anyhow!("DB-Sperre"))?;
            f(&mut db)
        })
        .await?
    }
    async fn refresh(&self) -> Result<Value> {
        let root = self.cfg.project.clone();
        let (entries, errors) = tokio::task::spawn_blocking(move || catalog::scan(&root)).await??;
        let count = entries.len();
        self.database(move |db| db.catalog(&entries)).await?;
        *self.errors.lock().unwrap() = errors.clone();
        Ok(json!({"entries":count,"errors":errors}))
    }
    fn job_path(&self, id: &str) -> PathBuf {
        self.cfg.state.join("jobs").join(format!("{id}.json"))
    }

    async fn complete_job(
        &self,
        id: String,
        state: &'static str,
        code: Option<i32>,
        action: &'static str,
        detail: String,
    ) -> Result<()> {
        self.database(move |db| {
            let tx = db.0.unchecked_transaction()?;
            if find_active_job(db, &id)?.is_some() {
                db.set_job(&id, state, None, code)?;
                db.event(Some(&id), action, &detail)?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }

    async fn complete_recovery(&self, id: String, marker: &str) -> Result<()> {
        let (action, detail) = match marker {
            "handoff" => ("job.handoff.expired", "Vordergrundauftrag nicht uebernommen"),
            "unstarted" => ("job.recovered", "Explizit bestaetigt; Ausfuehrung nicht begonnen"),
            "group-gone" => (
                "job.recovered",
                "Explizit bestaetigt; lokale Prozessgruppe nicht mehr vorhanden; Ergebnis unbekannt",
            ),
            "checked" => (
                "job.recovered",
                "Explizit bestaetigt; Altauftrag ohne Ausfuehrungssperre; Runner, Kindprozesse und Zieloperation laut Bedienperson beendet; Ergebnis unbekannt",
            ),
            _ => bail!("Ungueltige Wiederherstellungsmarkierung"),
        };
        // A previous attempt can have published the marker and failed
        // before syncing the directory or recording the database transition.
        runtime::sync_job_directory(&self.job_path(&id))?;
        self.complete_job(id, "interrupted", None, action, detail.into())
            .await
    }

    async fn record_recovery(&self, id: String, path: &Path, marker: &str) -> Result<()> {
        // The caller holds the execution lease. Persist the fence before
        // freeing resources; the monitor can finish the audit after a crash.
        runtime::write_job_file(path, "recovered", marker)?;
        self.complete_recovery(id, marker).await
    }

    async fn recover(&self, id: String, checked: &Value) -> Result<Value> {
        let _guard = self.gate.lock().await;
        let lookup = id.clone();
        let job = self
            .database(move |db| find_active_job(db, &lookup))
            .await?
            .context("Kein aktiver Auftrag mit dieser ID")?;
        let path = self.job_path(&id);
        let spec = load_spec(&path)?.context("Auftragsdatei fehlt")?;
        let guarded = spec.resources.is_some();
        let _lease =
            runtime::try_job_lease(&path, guarded)?.context("Auftrag wird noch ausgefuehrt")?;
        if guarded {
            anyhow::ensure!(handoff_expired(&path)?, "Auftrag noch in der Startfrist");
        } else {
            anyhow::ensure!(
                LEGACY_CHECKS
                    .iter()
                    .all(|check| checked.as_array().is_some_and(|c| c.contains(&json!(check)))),
                "Aelterer Auftrag ohne Ausfuehrungssperre: Pruefung von Runner, Kindprozessen und Zieloperation bestaetigen"
            );
            let created = chrono::DateTime::parse_from_rfc3339(
                job["created"].as_str().context("Startzeit fehlt")?,
            )?;
            anyhow::ensure!(
                chrono::Utc::now().signed_duration_since(created) >= chrono::Duration::seconds(15),
                "Auftrag noch in der Startfrist"
            );
            if !spec.direct {
                runtime::ensure_legacy_pane_ended(&self.cfg, &id, job["pane"].as_str()).await?;
            }
        }
        anyhow::ensure!(
            job_result(&path)?.is_none(),
            "Auftrag hat bereits ein Ergebnis"
        );
        if let Some(marker) = runtime::read_job_file(&path.with_extension("recovered"))? {
            self.complete_recovery(id, &marker).await?;
        } else {
            let marker = match runtime::read_job_file(&path.with_extension("started"))? {
                Some(group) => {
                    anyhow::ensure!(
                        runtime::job_group_is_gone(&group)?,
                        "Lokale Prozessgruppe noch vorhanden"
                    );
                    if guarded {
                        "group-gone"
                    } else {
                        "checked"
                    }
                }
                None if guarded => "unstarted",
                None => "checked",
            };
            self.record_recovery(id, &path, marker).await?;
        }
        Ok(
            json!({"maintenance":true,"message":"Auftrag als unterbrochen abgeschlossen; Sperren freigegeben."}),
        )
    }

    async fn reconcile(&self) -> Result<()> {
        let jobs = self.database(|db| active_jobs(db)).await?;
        self.reconciliations
            .lock()
            .unwrap()
            .retain(|id, _| jobs.iter().any(|job| job["id"] == id.as_str()));
        for job in jobs {
            let id = job["id"].as_str().unwrap().to_string();
            let _guard = self.gate.lock().await;
            let lookup = id.clone();
            // Re-read under the same gate as launch and recovery.
            if let Some(job) = self
                .database(move |db| find_active_job(db, &lookup))
                .await?
            {
                if let Err(error) = self.reconcile_job(id.clone(), job).await {
                    eprintln!("Jobabgleich: {error}");
                    self.reconciliations.lock().unwrap().insert(
                        id,
                        Reconciliation {
                            detail: format!("Abgleich fehlgeschlagen: {error}"),
                            legacy: false,
                        },
                    );
                }
            }
        }
        Ok(())
    }

    async fn reconcile_job(&self, id: String, job: Value) -> Result<()> {
        let path = self.job_path(&id);
        if let Some(code) = job_result(&path)? {
            let state = if code == 0 { "finished" } else { "failed" };
            return self
                .complete_job(id, state, Some(code), "job.end", format!("Exit {code}"))
                .await;
        }
        if let Some(marker) = runtime::read_job_file(&path.with_extension("recovered"))? {
            return self.complete_recovery(id, &marker).await;
        }
        let spec = load_spec(&path)?;
        let direct = spec.as_ref().is_some_and(|spec| spec.direct);
        let guarded = spec.as_ref().is_some_and(|spec| spec.resources.is_some());
        let mut pane = None;
        let mut detail = String::new();
        let mut assign = |found: Result<String>| match found {
            Ok(found) => pane = Some(found),
            Err(error) => detail = error.to_string(),
        };
        let state = if guarded {
            match runtime::try_job_lease(&path, true)? {
                None => {
                    if !direct && job["pane"].is_null() {
                        assign(runtime::find_job_pane(&self.cfg, &id).await);
                    }
                    "running"
                }
                Some(_lease) if handoff_expired(&path)? => {
                    if direct
                        && runtime::read_job_file(&path.with_extension("started"))?.is_none()
                        && runtime::read_job_file(&path.with_extension("result"))?.is_none()
                    {
                        return self.record_recovery(id, &path, "handoff").await;
                    }
                    detail = match runtime::read_job_file(&path.with_extension("started"))? {
                        None => "Kein Start des Auftrags nachgewiesen",
                        Some(group) if runtime::job_group_is_gone(&group)? => {
                            "Runner und lokale Prozessgruppe beendet, Ergebnis fehlt"
                        }
                        Some(_) => "Runner beendet, lokale Prozessgruppe noch vorhanden",
                    }
                    .into();
                    "unknown"
                }
                Some(_) => "starting",
            }
        } else if direct {
            if runtime::try_job_lease(&path, false)?.is_none() {
                "running"
            } else {
                detail = "Altauftrag ohne Ausfuehrungssperre, Ergebnis fehlt".into();
                "unknown"
            }
        } else {
            assign(runtime::find_job_pane(&self.cfg, &id).await);
            if pane.is_some() {
                "running"
            } else {
                "unknown"
            }
        };
        self.reconciliations.lock().unwrap().insert(
            id.clone(),
            Reconciliation {
                detail,
                legacy: spec.is_some() && !guarded,
            },
        );
        if job["state"] != state || pane.as_deref().is_some_and(|p| job["pane"] != p) {
            self.database(move |db| db.set_job(&id, state, pane.as_deref(), None))
                .await?;
        }
        Ok(())
    }
    async fn launch(
        &self,
        label: String,
        kind: &str,
        argv: Vec<String>,
        resources: Vec<String>,
        runner: Option<u64>,
    ) -> Result<Value> {
        let _guard = self.gate.lock().await;
        self.launch_locked(label, kind, argv, resources, runner, None)
            .await
    }

    async fn launch_locked(
        &self,
        label: String,
        kind: &str,
        argv: Vec<String>,
        resources: Vec<String>,
        runner: Option<u64>,
        compose_source: Option<&Path>,
    ) -> Result<Value> {
        let jobs = self.database(|db| active_jobs(db)).await?;
        if jobs.len() >= self.cfg.max_running {
            bail!("Parallelitaetsgrenze erreicht")
        }
        if !resources.is_empty() {
            for job in jobs {
                let path = self.job_path(job["id"].as_str().unwrap());
                let reserved = load_spec(&path)
                    .ok()
                    .flatten()
                    .and_then(|job| job.resources);
                if reserved.is_none_or(|reserved| resources_conflict(&reserved, &resources)) {
                    bail!("Zielressource bereits belegt; laufenden Auftrag pruefen")
                }
            }
        }
        let direct = !self.preferences.lock().unwrap().tmux_enabled;
        anyhow::ensure!(
            !direct || runner.is_some(),
            "Ohne tmux bitte den Auftrag im Vordergrund der TUI starten"
        );
        // A client left open during an update would run the job with its own,
        // older binary. Refuse it before reserving anything.
        anyhow::ensure!(
            !direct || runner == Some(runtime::RUNNER_PROTOCOL),
            "Ansible TUI wurde aktualisiert. Diese Oberflaeche schliessen und neu oeffnen, dann den Auftrag erneut starten"
        );
        if !direct {
            runtime::session(&self.cfg).await?;
        }
        let id = format!(
            "{}-{}",
            chrono::Utc::now().timestamp_micros(),
            std::process::id()
        );
        let path = self.job_path(&id);
        if let Some(source) = compose_source {
            let backup = path.with_file_name(format!("compose-{id}.before"));
            let mut backup = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(backup)?;
            std::io::copy(&mut fs::File::open(source)?, &mut backup)?;
        }
        let spec = JobSpec {
            id: id.clone(),
            cwd: self.cfg.project.clone(),
            argv,
            direct,
            resources: Some(resources),
            pane_marked: !direct,
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        std::io::Write::write_all(&mut file, &serde_json::to_vec(&spec)?)?;
        file.sync_all()?;
        runtime::create_job_lease(&path)?;
        let ident = id.clone();
        let lab = label.clone();
        let kind = kind.to_string();
        self.database(move |db| {
            let tx = db.0.unchecked_transaction()?;
            db.add_job(&ident, &lab, &kind)?;
            db.event(
                Some(&ident),
                "job.requested",
                "Auftrag im lokalen Betriebskontext",
            )?;
            tx.commit()?;
            Ok(())
        })
        .await?;
        if direct {
            return Ok(json!({"id":id,"direct_path":path}));
        }
        let exe = std::env::current_exe()?.display().to_string();
        let command = vec![
            exe,
            "--config".into(),
            self.config_path.display().to_string(),
            "run-job".into(),
            path.display().to_string(),
        ];
        let window_name = format!("{label} [{id}]");
        match runtime::new_window(
            &self.cfg,
            &window_name,
            Some(&id),
            &command,
            &self.cfg.project,
        )
        .await
        {
            Ok(pane) => {
                let i = id.clone();
                let p = pane.clone();
                self.database(move |db| db.set_job(&i, "running", Some(&p), None))
                    .await?;
                Ok(json!({"id":id,"pane":pane}))
            }
            Err(error) => {
                let i = id.clone();
                // Dispatch might have succeeded before a lost tmux response. Reconcile by ID;
                // retain the lock rather than allow an accidental second deployment.
                self.database(move |db| db.set_job(&i, "unknown", None, None))
                    .await?;
                Err(error)
            }
        }
    }
    fn host(&self, name: &str) -> Result<Host> {
        self.hosts
            .lock()
            .unwrap()
            .iter()
            .find(|h| h.name == name)
            .cloned()
            .context("Host fehlt; Inventory explizit aktualisieren")
    }
    pub async fn request(self: &Arc<Self>, r: Value) -> Result<Value> {
        let method = r["method"].as_str().unwrap_or("");
        let runner =
            (r["terminal"] == true).then(|| r["runner_protocol"].as_u64().unwrap_or_default());
        {
            let flags = self.preferences.lock().unwrap();
            anyhow::ensure!(
                flags.docker_enabled
                    || !(method.starts_with("docker.") || method.starts_with("compose.")),
                "Docker ist in den Einstellungen deaktiviert"
            );
            anyhow::ensure!(
                flags.ssh_enabled || !matches!(method, "ssh.start" | "tunnel.start"),
                "SSH und Tunnel sind in den Einstellungen deaktiviert"
            );
            anyhow::ensure!(
                flags.tmux_enabled || method != "tmux.list",
                "tmux ist in den Einstellungen deaktiviert"
            );
        }
        match method {
            "tmux.list" => runtime::tmux_sessions(&self.cfg).await,
            "status" => Ok(
                json!({"version":env!("CARGO_PKG_VERSION"),"project":self.cfg.project,"errors":self.errors.lock().unwrap().clone(),"max_running":self.cfg.max_running}),
            ),
            "catalog.list" => {
                let language = match r.get("lang") {
                    None => self.cfg.language.as_str(),
                    Some(value) => value
                        .as_str()
                        .context("Catalog language must be de or en")?,
                };
                anyhow::ensure!(
                    matches!(language, "de" | "en"),
                    "Unsupported catalog language"
                );
                let language = language.to_string();
                let docker = self.preferences.lock().unwrap().docker_enabled;
                self.database(move |db| {
                    let mut entries = db.entries()?;
                    if !docker {
                        entries.retain(|entry| !catalog::docker_command(entry));
                    }
                    for entry in &mut entries {
                        entry.localize(&language);
                    }
                    Ok(serde_json::to_value(entries)?)
                })
                .await
            }
            "catalog.refresh" => self.refresh().await,
            "jobs.list" => {
                let mut jobs = self
                    .database(|db| {
                        let mut jobs = db.jobs()?;
                        for active in active_jobs(db)? {
                            if !jobs.iter().any(|job| job["id"] == active["id"]) {
                                jobs.push(active);
                            }
                        }
                        Ok(jobs)
                    })
                    .await?;
                let prefs = self.preferences.lock().unwrap().clone();
                let auto_focus =
                    prefs.docker_enabled && prefs.tmux_enabled && prefs.docker_auto_focus;
                for job in &mut jobs {
                    job["auto_focus"] = json!(auto_focus);
                    if ["running", "starting", "unknown"]
                        .contains(&job["state"].as_str().unwrap_or(""))
                    {
                        if let Some(id) = job["id"].as_str().map(str::to_string) {
                            if let Some(check) = self.reconciliations.lock().unwrap().get(&id) {
                                job["reconciliation"] =
                                    json!({"detail":check.detail,"legacy":check.legacy});
                            }
                            let path = self
                                .cfg
                                .state
                                .join("jobs")
                                .join(format!("{id}.interaction.json"));
                            if let Ok(meta) = fs::metadata(&path) {
                                if meta.len() < 4096
                                    && meta
                                        .modified()
                                        .ok()
                                        .and_then(|at| at.elapsed().ok())
                                        .is_some_and(|age| age >= Duration::from_millis(300))
                                {
                                    if let Some(value) = fs::read(&path)
                                        .ok()
                                        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                                    {
                                        if value["state"] == "input" {
                                            job["needs_input"] = json!(true);
                                            job["interaction_token"] = value["token"].clone();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(json!(jobs))
            }
            "events.list" => self.database(|db| Ok(json!(db.events()?))).await,
            "events.clear" => {
                anyhow::ensure!(r["confirm"] == "clear-events", "Verlaufleeren bestaetigen");
                self.database(|db| db.clear_events()).await?;
                Ok(
                    json!({"maintenance":true,"message":"Verlauf geleert. Auftraege und Ergebnisse erhalten."}),
                )
            }
            "job.recover" => {
                let id = r["id"].as_str().context("Job fehlt")?.to_string();
                anyhow::ensure!(r["confirm"] == id, "Job-ID zur Bestaetigung erforderlich");
                self.recover(id, &r["checked"]).await
            }
            "job.ack" | "job.log.clear" | "job.close" => {
                let _guard = self.gate.lock().await;
                let id = r["id"].as_str().context("Job fehlt")?.to_string();
                anyhow::ensure!(r["confirm"] == id, "Job-ID zur Bestaetigung erforderlich");
                let lookup = id.clone();
                let job = self
                    .database(move |db| db.job(&lookup))
                    .await?
                    .context("Job unbekannt")?;
                anyhow::ensure!(
                    ["finished", "failed", "interrupted"]
                        .contains(&job["state"].as_str().unwrap_or("")),
                    "Nur abgeschlossene Auftraege: laufende/unklare Auftraege bleiben erhalten"
                );
                let method = r["method"].as_str().unwrap();
                if method == "job.ack" {
                    self.database(move |db| db.acknowledge(&id)).await?;
                    return Ok(
                        json!({"maintenance":true,"message":"Fehler quittiert. Urspruenglicher Exitcode bleibt erhalten."}),
                    );
                }
                if method == "job.close" {
                    let pane = job["pane"].as_str().context("Terminal fehlt")?;
                    let (dead, _) = runtime::job_terminal(&self.cfg, pane, &id).await?;
                    anyhow::ensure!(dead, "Nur beendete Auftragsterminals schliessen");
                    let mut cmd = runtime::tmux(&self.cfg);
                    cmd.args(["kill-pane", "-t", pane]);
                    runtime::output(cmd, 5).await?;
                } else {
                    let path = self.cfg.state.join("jobs").join(format!("{id}.log"));
                    tokio::task::spawn_blocking(move || runtime::clear_log(&path)).await??;
                }
                let message = if method == "job.close" {
                    "Beendetes Terminal geschlossen. Auftrag erhalten."
                } else {
                    "Ausgabelog samt Rotationen geleert. Auftrag erhalten."
                };
                let action = method.to_string();
                self.database(move |db| db.event(Some(&id), &action, message))
                    .await?;
                Ok(json!({"maintenance":true,"message":message}))
            }
            "job.capture" | "job.log.read" => {
                let id = r["id"].as_str().context("Job fehlt")?;
                let lookup = id.to_string();
                let j = self
                    .database(move |db| db.job(&lookup))
                    .await?
                    .context("Job unbekannt")?;
                let path = self.cfg.state.join("jobs").join(format!("{id}.log"));
                if r["method"] == "job.log.read" {
                    let bytes = tokio::task::spawn_blocking(move || match fs::read(path) {
                        Ok(bytes) => Ok(bytes),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                        Err(e) => Err(e),
                    })
                    .await??;
                    let start = bytes.len().saturating_sub(256 * 1024);
                    return Ok(json!({"output":String::from_utf8_lossy(&bytes[start..])}));
                }
                let _guard = self.gate.lock().await;
                if r["confirm"] != id {
                    bail!(
                        "Ausgabe kann Geheimdaten enthalten; Job-ID zur Bestaetigung erforderlich"
                    )
                }
                let pane = j["pane"].as_str().context("Pane fehlt")?;
                let (dead, _) = runtime::job_terminal(&self.cfg, pane, id).await?;
                anyhow::ensure!(!dead, "Nur laufende Auftragsterminals aufzeichnen");
                let argv = vec![
                    std::env::current_exe()?.display().to_string(),
                    "--config".into(),
                    self.config_path.display().to_string(),
                    "log-sink".into(),
                    path.display().to_string(),
                ];
                let mut c = runtime::tmux(&self.cfg);
                c.args(["pipe-pane", "-O", "-t", pane]);
                c.arg(shell_words::join(argv));
                runtime::output(c, 5).await?;
                let id = id.to_string();
                self.database(move |db| {
                    db.event(
                        Some(&id),
                        "job.output.capture",
                        "Ausgabeaufzeichnung explizit aktiviert, max. 5 x 10 MiB",
                    )
                })
                .await?;
                Ok(json!({"enabled":true,"output_only":true}))
            }
            "settings.get" => Ok(self.settings()),
            "settings.update" => {
                let prefs: Preferences = serde_json::from_value(r["values"].clone())?;
                prefs.validate()?;
                let changed_group = {
                    let mut current = self.preferences.lock().unwrap();
                    let changed_group = current.docker_group != prefs.docker_group
                        || current.docker_enabled != prefs.docker_enabled;
                    prefs.save(&self.cfg.state.join("preferences.json"))?;
                    *current = prefs;
                    drop(current);
                    changed_group
                };
                if changed_group {
                    self.clear_inventory();
                }
                for snapshot in self.docker_cache.lock().unwrap().values_mut() {
                    snapshot.next = Instant::now();
                }
                self.database(|db| {
                    db.event(None, "settings.update", "Add-on-Einstellungen gespeichert")
                })
                .await?;
                Ok(self.settings())
            }
            "inventory.clear" => {
                if r["confirm"] != "clear-cache" {
                    bail!("Cacheleeren bestaetigen")
                }
                self.clear_inventory();
                self.database(|db| {
                    db.event(
                        None,
                        "inventory.clear",
                        "Nur RAM-Host-/Gruppen-/Docker-Cache geleert",
                    )
                })
                .await?;
                Ok(json!({"cleared":true}))
            }
            "control.defaults" => {
                if !self.preferences.lock().unwrap().target_defaults {
                    return Ok(json!({"values":{},"hint":"Zielvorgaben deaktiviert"}));
                }
                let command = r["command"].as_str().context("Befehl fehlt")?.to_string();
                let root = self.cfg.project.clone();
                let entry = tokio::task::spawn_blocking(move || {
                    let (entries, _) = catalog::scan(&root)?;
                    entries
                        .into_iter()
                        .find(|e| e.kind == "command" && e.reference == command)
                        .context("Befehl fehlt")
                })
                .await??;
                let Some(group) = entry.target_hint.as_ref() else {
                    return Ok(
                        json!({"values":{},"hint":"Keine eindeutige statische Zielgruppe; bitte selbst waehlen"}),
                    );
                };
                if !self.inventory_loaded.load(Ordering::SeqCst) {
                    self.load_inventory().await?;
                }
                if !self.groups.lock().unwrap().contains(group) {
                    return Ok(
                        json!({"values":{},"hint":format!("Zielgruppe {group} fehlt im Inventory; Auswahl bleibt offen")}),
                    );
                }
                let values: serde_json::Map<String, Value> = entry
                    .fields
                    .iter()
                    .filter(|f| {
                        f["completion"]["source"] == "inventory.targets"
                            && f["sensitive"] != true
                            && f["binding"]["name"] == "--limit"
                    })
                    .filter_map(|f| {
                        f["id"].as_str().map(|id| {
                            (
                                id.into(),
                                if f["type"] == "array" {
                                    json!([group])
                                } else {
                                    json!(group)
                                },
                            )
                        })
                    })
                    .collect();
                Ok(
                    json!({"values":values,"hint":format!("Vorauswahl aus Playbook-Zielen: {group}. Aenderbar vor dem Start.")}),
                )
            }
            "inventory.refresh" => self.load_inventory().await,
            "docker.discover" => {
                if (r["force"] == true || !self.inventory_loaded.load(Ordering::SeqCst))
                    && !self.discovering.swap(true, Ordering::SeqCst)
                {
                    let state = self.clone();
                    let epoch = self.inventory_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        if let Err(error) = state.load_inventory_at(epoch).await {
                            if state.inventory_epoch.load(Ordering::SeqCst) == epoch {
                                *state.inventory_error.lock().unwrap() = Some(error.to_string());
                            }
                        }
                        state.discovering.store(false, Ordering::SeqCst);
                    });
                }
                Ok(self.docker_hosts())
            }
            "docker.hosts" => Ok(self.docker_hosts()),
            "docker.snapshot" => {
                let name = r["host"].as_str().context("Host fehlt")?;
                let h = self.host(name)?;
                if !h.docker_deployment {
                    bail!("Host nicht in Docker-Deploymentgruppe")
                }
                Ok(self
                    .docker_cache
                    .lock()
                    .unwrap()
                    .get(name)
                    .map(|c| c.value.clone())
                    .unwrap_or_else(|| json!({"host":name,"state":"pending","rows":[]})))
            }
            "hosts.list" => Ok(json!(self.hosts.lock().unwrap().clone())),
            "completion.query" => {
                let prefix = r["prefix"].as_str().unwrap_or("");
                let source = r["source"].as_str().unwrap_or("");
                let mut choices: Vec<String> = match source {
                    "inventory.targets" => {
                        let mut v: Vec<String> = self
                            .hosts
                            .lock()
                            .unwrap()
                            .iter()
                            .map(|h| h.name.clone())
                            .collect();
                        v.extend(self.groups.lock().unwrap().clone());
                        v
                    }
                    "commands" => {
                        self.database(|db| {
                            Ok(db
                                .entries()?
                                .into_iter()
                                .filter(|e| e.kind == "command")
                                .map(|e| e.reference)
                                .collect())
                        })
                        .await?
                    }
                    _ => vec![],
                };
                choices.sort();
                choices.dedup();
                Ok(json!(choices
                    .into_iter()
                    .filter(|s| s.starts_with(prefix))
                    .take(10000)
                    .collect::<Vec<_>>()))
            }
            "playbook.start" => {
                anyhow::ensure!(
                    !catalog::has_controller(&self.cfg.project),
                    "Bei Controller-Projekten den registrierten Befehl verwenden"
                );
                let selected = r["playbook"].as_str().context("Playbook fehlt")?;
                let path = std::path::Path::new(selected);
                let root = self.cfg.project.canonicalize()?;
                anyhow::ensure!(
                    catalog::playbook_paths(&root)?
                        .iter()
                        .any(|candidate| candidate == path)
                        && root
                            .join(path)
                            .canonicalize()
                            .is_ok_and(|p| p.starts_with(&root)),
                    "Playbook liegt ausserhalb des Katalogs"
                );
                let mut argv = vec!["ansible-playbook".to_string()];
                if let Some(inventory) = self.cfg.inventory_path() {
                    argv.extend(["-i".to_string(), inventory.display().to_string()]);
                }
                if r["check"] == true {
                    argv.push("--check".into());
                }
                if let Some(limit) = r["limit"].as_str().filter(|s| !s.is_empty()) {
                    anyhow::ensure!(
                        limit.len() <= 8192 && !limit.contains('\0'),
                        "Ungueltiges Limit"
                    );
                    argv.push(format!("--limit={limit}"));
                }
                argv.extend(["--".to_string(), selected.to_string()]);
                self.launch(
                    format!("Ansible {selected}"),
                    "control",
                    argv,
                    vec!["project".into()],
                    runner,
                )
                .await
            }
            "control.start" => {
                let name = r["command"].as_str().context("Befehl fehlt")?;
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                {
                    bail!("Ungueltiger Befehl")
                }
                let root = self.cfg.project.clone();
                let n = name.to_string();
                let entry: Entry = tokio::task::spawn_blocking(move || {
                    let (entries, _errors) = catalog::scan(&root)?;
                    entries
                        .into_iter()
                        .find(|e| e.kind == "command" && e.reference == n)
                        .context("Befehl nicht vorhanden")
                })
                .await??;
                anyhow::ensure!(
                    self.preferences.lock().unwrap().docker_enabled
                        || !catalog::docker_command(&entry),
                    "Docker ist in den Einstellungen deaktiviert"
                );
                let args = if r.get("values").is_some() {
                    catalog::arguments(&entry, &r["values"])?
                } else {
                    let a = r["args"].as_array().context("Argumentliste fehlt")?;
                    a.iter()
                        .map(|v| Ok(v.as_str().context("Argument muss Text sein")?.to_string()))
                        .collect::<Result<Vec<_>>>()?
                };
                if args.len() > 128 || args.iter().any(|a| a.len() > 8192 || a.contains('\0')) {
                    bail!("Argumentgrenze")
                }
                let mut argv = vec![
                    "bash".into(),
                    self.cfg.project.join("bin/control").display().to_string(),
                    name.into(),
                ];
                let mut resources = vec!["project".into()];
                if let Some(target) = control_limit(&args)? {
                    if target
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_.-,".contains(c))
                    {
                        let names = target.split(',').collect::<Vec<_>>();
                        let hosts = self.hosts.lock().unwrap();
                        let groups = self.groups.lock().unwrap();
                        if names.iter().all(|n| {
                            *n != "all"
                                && !groups.iter().any(|group| group == *n)
                                && hosts.iter().any(|h| h.name == *n)
                        }) {
                            resources = names.iter().map(|n| format!("host:{n}")).collect();
                            resources.sort_unstable();
                            resources.dedup();
                        }
                    }
                }
                argv.extend(args);
                self.launch(
                    format!("Ansible {name}"),
                    "control",
                    argv,
                    resources,
                    runner,
                )
                .await
            }
            "ssh.start" => {
                let h = self.host(r["host"].as_str().context("Host fehlt")?)?;
                let argv = runtime::ssh_argv(&self.cfg, &h, true, &[])?;
                self.launch(format!("SSH {}", h.name), "ssh", argv, vec![], runner)
                    .await
            }
            "tunnel.start" => {
                let h = self.host(r["host"].as_str().context("Host fehlt")?)?;
                let local = r["local_port"]
                    .as_u64()
                    .filter(|p| *p > 0 && *p < 65536)
                    .context("Lokaler Port ungueltig")?;
                let target = r["target"].as_str().context("Tunnelziel fehlt")?;
                if target.is_empty()
                    || !target
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))
                {
                    bail!("Ungueltiger Tunnelzielname")
                }
                let port = r["target_port"]
                    .as_u64()
                    .filter(|p| *p > 0 && *p < 65536)
                    .context("Zielport ungueltig")?;
                let mut argv = runtime::ssh_argv(&self.cfg, &h, false, &[])?;
                let dest = argv.pop().unwrap();
                argv.extend([
                    "-N".into(),
                    "-o".into(),
                    "ExitOnForwardFailure=yes".into(),
                    "-L".into(),
                    format!("127.0.0.1:{local}:{target}:{port}"),
                    dest,
                ]);
                self.launch(
                    format!("Tunnel {} :{local}", h.name),
                    "tunnel",
                    argv,
                    vec![],
                    runner,
                )
                .await
            }
            "docker.list" | "docker.stats" => {
                let h = self.host(r["host"].as_str().context("Host fehlt")?)?;
                runtime::docker(&self.cfg, &h, r["method"] == "docker.stats").await
            }
            "docker.inspect" => {
                let h = self.host(r["host"].as_str().context("Host fehlt")?)?;
                let id = r["container"].as_str().context("Container fehlt")?;
                runtime::valid_object(id)?;
                let remote=vec!["docker".into(),"inspect".into(),"--format".into(),"{\"name\":{{json .Name}},\"state\":{{json .State.Status}},\"image\":{{json .Config.Image}},\"ports\":{{json .NetworkSettings.Ports}},\"mounts\":{{json .Mounts}}}".into(),id.into()];
                let argv = runtime::ssh_argv(&self.cfg, &h, false, &remote)?;
                let mut c = tokio::process::Command::new(&argv[0]);
                c.env("PATH", self.cfg.command_path());
                c.args(&argv[1..]);
                Ok(serde_json::from_str(&runtime::output(c, 20).await?)?)
            }
            "compose.list" => {
                let host = r["host"].as_str().context("Host fehlt")?;
                let _ = self.host(host)?;
                runtime::valid_object(host)?;
                let root = self.cfg.compose_root.clone();
                let host = host.to_string();
                tokio::task::spawn_blocking(move || {
                    let base = root.canonicalize()?;
                    let dir = base.join(host);
                    anyhow::ensure!(
                        dir.canonicalize()? == dir,
                        "Composepfad ausserhalb Hostquelle"
                    );
                    let mut found = vec![];
                    fn walk(
                        root: &std::path::Path,
                        base: &std::path::Path,
                        depth: usize,
                        out: &mut Vec<String>,
                    ) -> Result<()> {
                        if depth > 5 || out.len() > 1000 {
                            return Ok(());
                        }
                        for e in fs::read_dir(root)? {
                            let e = e?;
                            let t = e.file_type()?;
                            if t.is_symlink() {
                                continue;
                            }
                            if t.is_dir() {
                                walk(&e.path(), base, depth + 1, out)?
                            } else if [
                                "compose.yml",
                                "compose.yaml",
                                "docker-compose.yml",
                                "docker-compose.yaml",
                            ]
                            .contains(&e.file_name().to_str().unwrap_or(""))
                            {
                                out.push(e.path().strip_prefix(base)?.display().to_string());
                            }
                        }
                        Ok(())
                    }
                    walk(&dir, &base, 0, &mut found)?;
                    Ok(json!(found))
                })
                .await?
            }
            "compose.edit" => {
                let file = r["file"].as_str().context("Datei fehlt")?;
                let _guard = self.gate.lock().await;
                let (host, path) = compose_path(&self.cfg.compose_root, file)?;
                let _ = self.host(&host)?;
                let filename = path.to_str().context("Composepfad muss UTF-8 sein")?;
                let mut resources = vec![format!("host:{host}"), format!("compose:{filename}")];
                // Hard links can alias another host without changing the path.
                if path.metadata()?.nlink() > 1 {
                    resources.push("project".into());
                }
                self.launch_locked(
                    format!("Compose bearbeiten {host}"),
                    "editor",
                    vec!["nano".into(), filename.to_string()],
                    resources,
                    runner,
                    Some(&path),
                )
                .await
            }
            "docker.start" => {
                let h = self.host(r["host"].as_str().context("Host fehlt")?)?;
                let id = r["container"].as_str().context("Container fehlt")?;
                runtime::valid_object(id)?;
                let action = r["action"].as_str().context("Aktion fehlt")?;
                let remote: Vec<String> = match action {
                    "logs" => vec![
                        "docker",
                        "logs",
                        "--tail",
                        "200",
                        "--timestamps",
                        "--follow",
                        id,
                    ],
                    "shell" => vec!["docker", "exec", "-it", id, "sh"],
                    "start" | "stop" | "restart" => {
                        if r["confirm"] != format!("{}:{id}:{action}", h.name) {
                            bail!("Bestaetigung stimmt nicht")
                        };
                        vec!["docker", action, id]
                    }
                    _ => bail!("Docker-Aktion nicht freigegeben"),
                }
                .into_iter()
                .map(String::from)
                .collect();
                let argv = runtime::ssh_argv(&self.cfg, &h, action == "shell", &remote)?;
                let resources = if ["start", "stop", "restart"].contains(&action) {
                    vec![format!("host:{}", h.name)]
                } else {
                    vec![]
                };
                self.launch(
                    format!("Docker {action} {}", h.name),
                    "docker",
                    argv,
                    resources,
                    runner,
                )
                .await
            }
            "job.stop" => {
                let _guard = self.gate.lock().await;
                let id = r["id"].as_str().context("Job fehlt")?.to_string();
                if r["confirm"] != id {
                    bail!("Job-ID zur Bestaetigung erforderlich")
                }
                let lookup = id.clone();
                let j = self
                    .database(move |db| find_active_job(db, &lookup))
                    .await?
                    .context("Kein aktiver Auftrag mit dieser ID")?;
                let pane = j["pane"].as_str().context("Pane fehlt")?;
                let (dead, _) = runtime::job_terminal(&self.cfg, pane, &id).await?;
                anyhow::ensure!(!dead, "Auftragsterminal ist bereits beendet");
                let mut c = runtime::tmux(&self.cfg);
                c.args(["send-keys", "-t", pane, "C-c"]);
                runtime::output(c, 5).await?;
                self.database(move |db| {
                    db.event(
                        Some(&id),
                        "job.interrupt.requested",
                        "Ctrl+C gesendet; Ergebnis noch offen",
                    )
                })
                .await?;
                Ok(json!({"requested":true}))
            }
            _ => bail!("Unbekannte API-Methode"),
        }
    }
}
pub async fn serve(cfg: Config, config_path: PathBuf) -> Result<()> {
    cfg.prepare()?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(cfg.state.join("service.lock"))?;
    lock.try_lock_exclusive().context("Dienst laeuft bereits")?;
    let db = Db::open(&cfg.state.join("catalog.sqlite3"))?;
    let socket = cfg.socket();
    if socket.exists() {
        fs::remove_file(&socket)?;
    }
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    let preferences = Preferences::load(&cfg)?;
    let state = Arc::new(State::new(cfg.clone(), config_path, db, preferences));
    state.refresh().await?;
    let docker_worker = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            docker_worker.poll_docker();
        }
    });
    let periodic = state.clone();
    tokio::spawn(async move {
        let mut interval =
            tokio::time::interval(std::time::Duration::from_secs(cfg.refresh_seconds));
        loop {
            interval.tick().await;
            if let Err(e) = periodic.refresh().await {
                *periodic.errors.lock().unwrap() =
                    vec![format!("Katalogrefresh fehlgeschlagen: {e}")];
            }
        }
    });
    let monitor = state.clone();
    tokio::spawn(async move {
        let mut i = tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            i.tick().await;
            if let Err(e) = monitor.reconcile().await {
                eprintln!("Jobabgleich: {e}");
            }
            let _guard = monitor.gate.lock().await;
            if monitor.cfg.tmux_socket.exists() {
                if !matches!(
                    monitor.database(|db| Ok(active_jobs(db)?.is_empty())).await,
                    Ok(true)
                ) {
                    continue;
                }
                let recorded_pane = |id: &str| {
                    let db = monitor
                        .db
                        .lock()
                        .map_err(|_| anyhow::anyhow!("DB-Sperre"))?;
                    Ok(db
                        .job(id)?
                        .and_then(|job| job["pane"].as_str().map(str::to_string)))
                };
                if let Err(e) = runtime::cleanup_session(&monitor.cfg, recorded_pane).await {
                    eprintln!("Tmux-Aufraeumen: {e}");
                }
            }
        }
    });
    let limit = Arc::new(Semaphore::new(16));
    loop {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>break,
            accepted=listener.accept()=>{let (mut stream,_)=accepted?;let Ok(permit)=limit.clone().try_acquire_owned()else{drop(stream);continue};let state=state.clone();tokio::spawn(async move{let _permit=permit;let work=async{let mut line=String::new();let mut reader=BufReader::new(&mut stream);let n=tokio::io::AsyncReadExt::take(&mut reader,65537).read_line(&mut line).await?;if n>65536{bail!("Anfrage zu gross")};let req:Value=serde_json::from_str(&line)?;let response=match state.request(req).await{Ok(v)=>json!({"ok":true,"data":v}),Err(e)=>json!({"ok":false,"error":e.to_string()})};stream.write_all(format!("{}\n",serde_json::to_string(&response)?).as_bytes()).await?;Ok::<(),anyhow::Error>(())};let _=tokio::time::timeout(std::time::Duration::from_secs(45),work).await;});}
        }
    }
    drop(lock);
    Ok(())
}
pub async fn call(cfg: &Config, mut req: Value) -> Result<Value> {
    if req["method"] == "catalog.list" && req.get("lang").is_none() {
        req["lang"] = Value::String(cfg.language.clone());
    }
    let mut stream = UnixStream::connect(cfg.socket())
        .await
        .context("Hintergrunddienst nicht erreichbar")?;
    stream.write_all(format!("{req}\n").as_bytes()).await?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let n = tokio::time::timeout(
        std::time::Duration::from_secs(40),
        tokio::io::AsyncReadExt::take(&mut reader, 8 * 1024 * 1024 + 1).read_line(&mut line),
    )
    .await??;
    if n > 8 * 1024 * 1024 {
        bail!("Antwort zu gross")
    };
    let v: Value = serde_json::from_str(&line)?;
    if v["ok"] != true {
        bail!("{}", v["error"].as_str().unwrap_or("Dienstfehler"))
    }
    Ok(v["data"].clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::symlink, time::SystemTime};

    fn state(root: &Path) -> Arc<State> {
        fs::create_dir(root.join("jobs")).unwrap();
        let cfg = Config {
            state: root.into(),
            project: root.into(),
            compose_root: root.join("compose"),
            tmux_enabled: false,
            ..Config::default()
        };
        let preferences = Preferences::from_config(&cfg);
        Arc::new(State::new(
            cfg,
            root.join("config"),
            Db::open(&root.join("test.db")).unwrap(),
            preferences,
        ))
    }

    fn expired_job(state: &State, id: &str, direct: bool) -> PathBuf {
        let path = state.job_path(id);
        let spec = JobSpec {
            id: id.into(),
            cwd: state.cfg.project.clone(),
            argv: vec!["/usr/bin/true".into()],
            direct,
            resources: Some(vec!["project".into()]),
            pane_marked: false,
        };
        fs::write(&path, serde_json::to_vec(&spec).unwrap()).unwrap();
        runtime::create_job_lease(&path).unwrap();
        fs::File::open(path.with_extension("execution.lock"))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(30))
            .unwrap();
        state.db.lock().unwrap().add_job(id, id, "test").unwrap();
        path
    }

    #[tokio::test]
    async fn recovery_requires_confirmation_free_lease_and_absent_process_group() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(temp.path());
        let path = expired_job(&state, "job", true);
        let recovery = json!({"method":"job.recover","id":"job","confirm":"job"});
        assert!(state
            .request(json!({"method":"job.recover","id":"job"}))
            .await
            .is_err());
        let lease = runtime::try_job_lease(&path, true).unwrap().unwrap();
        assert!(state.request(recovery.clone()).await.is_err());
        state.reconcile().await.unwrap();
        assert!(!path.with_extension("recovered").exists());
        drop(lease);

        runtime::record_job_group(&path).unwrap();
        state.reconcile().await.unwrap();
        assert_eq!(
            state.db.lock().unwrap().jobs().unwrap()[0]["state"],
            "unknown"
        );
        assert!(state.request(recovery.clone()).await.is_err());
        assert!(!path.with_extension("recovered").exists());

        runtime::write_job_file(&path, "started", "2147483647").unwrap();
        assert_eq!(state.request(recovery).await.unwrap()["maintenance"], true);
        state.reconcile().await.unwrap();
        assert!(runtime::run_job(&path, &state.cfg).await.is_err());
        let db = state.db.lock().unwrap();
        let jobs = db.jobs().unwrap();
        assert_eq!(jobs[0]["state"], "interrupted");
        assert!(jobs[0]["code"].is_null());
        let events = db.events().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["action"], "job.recovered");
    }

    #[tokio::test]
    async fn expired_unclaimed_handoff_is_fenced_but_uncertain_tmux_launch_keeps_reservation() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(temp.path());
        let direct = expired_job(&state, "direct", true);
        let tmux = expired_job(&state, "tmux", false);
        state.reconcile().await.unwrap();
        assert!(direct.with_extension("recovered").exists());
        assert!(runtime::run_job(&direct, &state.cfg).await.is_err());
        assert!(!tmux.with_extension("recovered").exists());
        {
            let db = state.db.lock().unwrap();
            let active = active_jobs(&db).unwrap();
            assert_eq!(active.len(), 1);
            assert_eq!(active[0]["id"], "tmux");
            assert_eq!(active[0]["state"], "unknown");
            assert_eq!(db.events().unwrap()[0]["action"], "job.handoff.expired");
        }
        let rejected = state
            .launch(
                "conflict".into(),
                "test",
                vec![],
                vec!["host:test".into()],
                None,
            )
            .await
            .unwrap_err();
        assert!(rejected.to_string().contains("Zielressource"));
        state
            .request(json!({"method":"job.recover","id":"tmux","confirm":"tmux"}))
            .await
            .unwrap();
        assert!(active_jobs(&state.db.lock().unwrap()).unwrap().is_empty());
        assert!(runtime::run_job(&tmux, &state.cfg).await.is_err());
    }

    #[tokio::test]
    async fn compose_alias_conflict_is_rejected_before_taking_a_backup() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(temp.path());
        let dir = state.cfg.compose_root.join("demo");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("compose.yml"), "fixture").unwrap();
        symlink("compose.yml", dir.join("alias.yml")).unwrap();
        state.hosts.lock().unwrap().push(Host {
            name: "demo".into(),
            docker_deployment: true,
            address: "example.invalid".into(),
            user: "fixture".into(),
            port: 22,
            key: None,
            extra: vec![],
            issue: None,
        });
        let edit = |file| {
            json!({"method":"compose.edit","file":file,"terminal":true,
            "runner_protocol":runtime::RUNNER_PROTOCOL})
        };
        let job = state.request(edit("demo/alias.yml")).await.unwrap();
        let id = job["id"].as_str().unwrap();
        let spec = load_spec(&state.job_path(id)).unwrap().unwrap();
        let canonical = dir.join("compose.yml").canonicalize().unwrap();
        assert_eq!(
            spec.resources.unwrap(),
            vec![
                "host:demo".into(),
                format!("compose:{}", canonical.display())
            ]
        );
        let rejected = state.request(edit("demo/compose.yml")).await.unwrap_err();
        assert!(rejected.to_string().contains("Zielressource"));
        let backups = fs::read_dir(temp.path().join("jobs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "before"))
            .collect::<Vec<_>>();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read_to_string(&backups[0]).unwrap(), "fixture");
        assert_eq!(
            backups[0].metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[tokio::test]
    async fn recorded_exit_takes_precedence_over_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(temp.path());
        let path = expired_job(&state, "job", true);
        assert_eq!(runtime::run_job(&path, &state.cfg).await.unwrap(), 0);
        assert!(state
            .request(json!({"method":"job.recover","id":"job","confirm":"job"}))
            .await
            .is_err());
        state.reconcile().await.unwrap();
        let db = state.db.lock().unwrap();
        assert_eq!(db.jobs().unwrap()[0]["state"], "finished");
        assert_eq!(db.jobs().unwrap()[0]["code"], 0);
        assert_eq!(db.events().unwrap()[0]["action"], "job.end");
    }

    fn add_history(state: &State, count: usize) {
        let db = state.db.lock().unwrap();
        let tx = db.0.unchecked_transaction().unwrap();
        for n in 0..count {
            tx.execute(
                "INSERT INTO jobs(id,label,kind,state,created,ended,code)
                 VALUES(?1,'newer','test','finished',?2,?2,0)",
                rusqlite::params![format!("newer-{n}"), format!("2099-01-01T00:00:00.{n:06}Z")],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }

    fn reopen(state: &State, max_running: usize) -> Arc<State> {
        let mut cfg = state.cfg.clone();
        cfg.max_running = max_running;
        let preferences = Preferences::from_config(&cfg);
        let db = Db::open(&cfg.state.join("test.db")).unwrap();
        Arc::new(State::new(cfg, state.config_path.clone(), db, preferences))
    }

    async fn start(state: &State) -> Result<Value> {
        state
            .launch(
                "next".into(),
                "test",
                vec!["/usr/bin/true".into()],
                vec!["host:test".into()],
                Some(runtime::RUNNER_PROTOCOL),
            )
            .await
    }

    #[tokio::test]
    async fn old_active_jobs_keep_control_beyond_the_history_limit() {
        for newer in [499, 500, 501] {
            for active in ["starting", "running", "unknown"] {
                let temp = tempfile::tempdir().unwrap();
                let state = state(temp.path());
                let path = expired_job(&state, "old", true);
                state
                    .db
                    .lock()
                    .unwrap()
                    .set_job("old", active, None, None)
                    .unwrap();
                add_history(&state, newer);

                let limited = reopen(&state, 1);
                let error = start(&limited).await.unwrap_err().to_string();
                assert!(error.contains("Parallelitaetsgrenze"), "{newer}: {error}");
                // Finished jobs do not count, so only the reservation blocks.
                let state = reopen(&state, 2);
                let error = start(&state).await.unwrap_err().to_string();
                assert!(error.contains("Zielressource"), "{newer}: {error}");
                assert!(state.db.lock().unwrap().jobs().unwrap().len() <= 500);
                let listed = state.request(json!({"method":"jobs.list"})).await.unwrap();
                let listed = listed.as_array().unwrap();
                assert_eq!(listed.iter().filter(|job| job["id"] == "old").count(), 1);

                runtime::write_job_file(&path, "result", "7").unwrap();
                state.reconcile().await.unwrap();
                state.reconcile().await.unwrap();
                {
                    let db = state.db.lock().unwrap();
                    let old = db.job("old").unwrap().unwrap();
                    assert_eq!((&old["state"], &old["code"]), (&json!("failed"), &json!(7)));
                    assert_eq!(db.events().unwrap().len(), 1);
                }
                start(&state).await.unwrap();
                for method in ["job.log.read", "job.ack", "job.log.clear"] {
                    state
                        .request(json!({"method":method,"id":"old","confirm":"old"}))
                        .await
                        .unwrap();
                }
            }
        }
    }

    struct FakeTmux {
        dir: PathBuf,
    }
    impl FakeTmux {
        fn panes(&self, text: &str) {
            fs::write(self.dir.join("panes"), text).unwrap();
        }
        fn reachable(&self, reachable: bool) {
            let down = self.dir.join("down");
            if reachable {
                let _ = fs::remove_file(down);
            } else {
                fs::write(down, "").unwrap();
            }
        }
        fn calls(&self, command: &str) -> usize {
            fs::read_to_string(self.dir.join("calls"))
                .unwrap_or_default()
                .lines()
                .filter(|line| line.split(' ').any(|word| word == command))
                .count()
        }
        fn assert_no_signal(&self) {
            for command in ["send-keys", "kill-pane", "kill-session", "respawn-pane"] {
                assert_eq!(self.calls(command), 0, "{command}");
            }
        }
    }

    /// Records each call, answers pane queries and loses every start response.
    fn tmux_state(root: &Path) -> (Arc<State>, FakeTmux) {
        let dir = root.join("fake");
        fs::create_dir(&dir).unwrap();
        let script = dir.join("tmux");
        let quoted = shell_words::quote(dir.to_str().unwrap()).into_owned();
        fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$*\" >> {quoted}/calls\n[ ! -e {quoted}/down ] || exit 1\n\
                 case \"$*\" in\n*new-window*) exit 1;;\n\
                 *list-panes*|*display-message*) cat {quoted}/panes;;\nesac\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        // A parallel test may fork while the script is still open for writing.
        // Linux then refuses to execute it until that child has called exec.
        for _ in 0..100 {
            if std::process::Command::new(&script).status().is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let fake = FakeTmux { dir };
        fake.panes("");
        let base = state(root);
        let mut cfg = base.cfg.clone();
        cfg.tmux_enabled = true;
        cfg.tmux = script.display().to_string();
        cfg.tmux_socket = root.join("private/tmux.sock");
        let preferences = Preferences::from_config(&cfg);
        let db = Db::open(&root.join("test.db")).unwrap();
        let state = State::new(cfg, root.join("config"), db, preferences);
        (Arc::new(state), fake)
    }

    async fn lost_start(state: &State) -> (String, PathBuf) {
        assert!(start(state).await.is_err());
        let id = active_jobs(&state.db.lock().unwrap()).unwrap()[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let path = state.job_path(&id);
        expire(&path);
        (id, path)
    }

    fn expire(path: &Path) {
        fs::File::open(path.with_extension("execution.lock"))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(30))
            .unwrap();
    }

    async fn listed(state: &Arc<State>, id: &str) -> Value {
        let jobs = state.request(json!({"method":"jobs.list"})).await.unwrap();
        let jobs = jobs.as_array().unwrap();
        jobs.iter().find(|job| job["id"] == id).unwrap().clone()
    }

    fn detail(job: &Value) -> &str {
        job["reconciliation"]["detail"].as_str().unwrap()
    }

    #[tokio::test]
    async fn lost_start_response_is_reassigned_once_and_keeps_the_original_exit() {
        for (code, expected) in [(0, "finished"), (9, "failed")] {
            let temp = tempfile::tempdir().unwrap();
            let (state, fake) = tmux_state(temp.path());
            let (id, path) = lost_start(&state).await;
            assert_eq!(listed(&state, &id).await["state"], "unknown");

            let lease = runtime::try_job_lease(&path, true).unwrap().unwrap();
            fake.panes(&format!("ansible-tui|%4|0||1|{id}|next [{id}]\n"));
            state.reconcile().await.unwrap();
            state.reconcile().await.unwrap();
            let job = listed(&state, &id).await;
            assert_eq!(
                (&job["state"], &job["pane"]),
                (&json!("running"), &json!("%4"))
            );
            assert_eq!(fake.calls("list-panes"), 1);
            assert!(start(&state).await.is_err());
            assert_eq!(fake.calls("new-window"), 1);

            runtime::write_job_file(&path, "result", &code.to_string()).unwrap();
            drop(lease);
            state.reconcile().await.unwrap();
            let job = listed(&state, &id).await;
            assert_eq!(
                (&job["state"], &job["code"]),
                (&json!(expected), &json!(code))
            );
            fake.assert_no_signal();
        }
    }

    #[tokio::test]
    async fn unproven_tmux_jobs_stay_reserved_with_a_reason_until_confirmed_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let (state, fake) = tmux_state(temp.path());
        let (id, path) = lost_start(&state).await;
        let recovery = json!({"method":"job.recover","id":id,"confirm":id});
        let lease = runtime::try_job_lease(&path, true).unwrap().unwrap();
        for (panes, reachable, reason) in [
            // Matching window name, but the pane carries no or another job ID.
            (
                format!("ansible-tui|%4|0||1||next [{id}]\n"),
                true,
                "ohne erwartete Auftragskennung",
            ),
            (
                format!("ansible-tui|%4|0||1|other|next [{id}]\n"),
                true,
                "Kein Terminal",
            ),
            (
                format!("ansible-tui|%4|0||1|{id}|renamed\n"),
                true,
                "Kein Terminal",
            ),
            (
                format!("ansible-tui|%4|0||1|{id}|a [{id}]\nansible-tui|%5|0||1|{id}|b [{id}]\n"),
                true,
                "Mehrere Terminals",
            ),
            (String::new(), false, "nicht erreichbar"),
        ] {
            fake.panes(&panes);
            fake.reachable(reachable);
            state.reconcile().await.unwrap();
            let job = listed(&state, &id).await;
            assert!(job["pane"].is_null());
            assert!(detail(&job).contains(reason), "{}", detail(&job));
            assert!(state.request(recovery.clone()).await.is_err());
        }
        drop(lease);

        // The test process stands in for a child that outlived its runner.
        runtime::record_job_group(&path).unwrap();
        state.reconcile().await.unwrap();
        let job = listed(&state, &id).await;
        assert_eq!(job["state"], "unknown");
        assert!(detail(&job).contains("Prozessgruppe noch vorhanden"));
        assert!(state.request(recovery.clone()).await.is_err());
        fake.reachable(true);
        let error = start(&state).await.unwrap_err().to_string();
        assert!(error.contains("Zielressource"));
        fake.assert_no_signal();

        runtime::write_job_file(&path, "started", "2147483647").unwrap();
        let (recovered, reconciled) =
            tokio::join!(state.request(recovery.clone()), state.reconcile());
        recovered.unwrap();
        reconciled.unwrap();
        assert!(state.request(recovery).await.is_err());
        assert!(runtime::run_job(&path, &state.cfg).await.is_err());
        state.reconcile().await.unwrap();
        assert_eq!(listed(&state, &id).await["state"], "interrupted");
        let recoveries = state
            .db
            .lock()
            .unwrap()
            .events()
            .unwrap()
            .iter()
            .filter(|event| event["action"] == "job.recovered")
            .count();
        assert_eq!(recoveries, 1);
        assert_eq!(fake.calls("new-window"), 1);
        fake.assert_no_signal();
    }

    #[tokio::test]
    async fn jobs_without_a_lease_need_documented_checks_and_no_live_pane() {
        let temp = tempfile::tempdir().unwrap();
        let (state, fake) = tmux_state(temp.path());
        let path = state.job_path("old");
        let spec = json!({"id":"old","cwd":temp.path(),"argv":["/usr/bin/true"]});
        fs::write(&path, spec.to_string()).unwrap();
        {
            let db = state.db.lock().unwrap();
            db.add_job("old", "old", "test").unwrap();
            db.set_job("old", "unknown", Some("%4"), None).unwrap();
        }
        let confirmed = json!({"method":"job.recover","id":"old","confirm":"old",
            "checked":["runner","children","target"]});
        let error = state.request(confirmed.clone()).await.unwrap_err();
        assert!(error.to_string().contains("Startfrist"));
        state
            .db
            .lock()
            .unwrap()
            .0
            .execute("UPDATE jobs SET created='2026-01-01T00:00:00Z'", [])
            .unwrap();
        state.reconcile().await.unwrap();
        assert_eq!(
            listed(&state, "old").await["reconciliation"]["legacy"],
            true
        );

        fake.panes("ansible-tui|%4|1|0|1||old [old]\n");
        for checked in [json!(null), json!(["runner", "target"])] {
            let mut request = confirmed.clone();
            request["checked"] = checked;
            let error = state.request(request).await.unwrap_err().to_string();
            assert!(error.contains("Kindprozessen"));
        }
        for panes in [
            "ansible-tui|%4|0||1||old [old]\n",
            "ansible-tui|%4|0||1||renamed\n",
            "ansible-tui|%4|1|0|1||old [old]\nansible-tui|%5|1|0|1||copy [old]\n",
            "unreadable\n",
        ] {
            fake.panes(panes);
            assert!(state.request(confirmed.clone()).await.is_err(), "{panes}");
        }
        fake.reachable(false);
        assert!(state.request(confirmed.clone()).await.is_err());
        assert!(!path.with_extension("recovered").exists());
        fake.reachable(true);

        // The number may belong to another identified job after a tmux restart.
        fake.panes("ansible-tui|%4|0||1|new|new [new]\n");
        state.request(confirmed).await.unwrap();
        assert!(runtime::run_job(&path, &state.cfg).await.is_err());
        state.reconcile().await.unwrap();
        let db = state.db.lock().unwrap();
        assert_eq!(db.job("old").unwrap().unwrap()["state"], "interrupted");
        let events = db.events().unwrap();
        assert_eq!(events.len(), 1);
        assert!(events[0]["detail"]
            .as_str()
            .unwrap()
            .contains("Bedienperson"));
        fake.assert_no_signal();
    }

    #[tokio::test]
    async fn outdated_clients_cannot_start_or_run_foreground_jobs() {
        #[derive(serde::Deserialize)]
        #[allow(dead_code)]
        struct RunnerBefore034 {
            id: String,
            cwd: PathBuf,
            argv: Vec<String>,
            #[serde(default)]
            direct: bool,
        }
        let temp = tempfile::tempdir().unwrap();
        let state = state(temp.path());
        for runner in [Some(0), Some(runtime::RUNNER_PROTOCOL - 1)] {
            let error = state
                .launch("old".into(), "test", vec![], vec!["project".into()], runner)
                .await
                .unwrap_err();
            assert!(error.to_string().contains("neu oeffnen"));
        }
        assert!(active_jobs(&state.db.lock().unwrap()).unwrap().is_empty());
        assert_eq!(fs::read_dir(temp.path().join("jobs")).unwrap().count(), 0);

        let job = start(&state).await.unwrap();
        let path = PathBuf::from(job["direct_path"].as_str().unwrap());
        let text = fs::read_to_string(&path).unwrap();
        assert!(serde_json::from_str::<RunnerBefore034>(&text).is_err());
        assert_eq!(runtime::run_job(&path, &state.cfg).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn pane_actions_need_a_job_id_or_a_matching_older_specification() {
        let temp = tempfile::tempdir().unwrap();
        let (state, fake) = tmux_state(temp.path());
        let path = state.job_path("job");
        let spec = |id: &str, marked: bool| {
            json!({"id":id,"cwd":temp.path(),"argv":["true"],"pane_marked":marked}).to_string()
        };
        let set_state = |job_state: &str| {
            let db = state.db.lock().unwrap();
            db.set_job("job", job_state, Some("%4"), None).unwrap();
        };
        state
            .db
            .lock()
            .unwrap()
            .add_job("job", "job", "test")
            .unwrap();
        let request = |method: &str| json!({"method":method,"id":"job","confirm":"job"});

        for content in [
            None,
            Some("{".to_string()),
            Some(spec("other", false)),
            Some(spec("job", true)),
        ] {
            match &content {
                Some(text) => fs::write(&path, text).unwrap(),
                None => assert!(!path.exists()),
            }
            fake.panes("ansible-tui|%4|0||1||job [job]\n");
            set_state("running");
            for method in ["job.stop", "job.capture"] {
                let error = state.request(request(method)).await.unwrap_err();
                assert!(error.to_string().contains("Auftragskennung"), "{error}");
            }
            fake.panes("ansible-tui|%4|1|0|1||job [job]\n");
            set_state("failed");
            assert!(state.request(request("job.close")).await.is_err());
        }
        // A read error is not the same as an older specification either.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        fake.panes("ansible-tui|%4|0||1||job [job]\n");
        set_state("running");
        assert!(state.request(request("job.stop")).await.is_err());
        assert_eq!(fake.calls("pipe-pane"), 0);
        fake.assert_no_signal();

        // The pane option proves the identity without the file.
        fake.panes("ansible-tui|%4|0||1|job|job [job]\n");
        state.request(request("job.stop")).await.unwrap();
        assert_eq!(fake.calls("send-keys"), 1);
        // A readable older specification keeps its job controllable.
        fs::remove_dir(&path).unwrap();
        fs::write(&path, spec("job", false)).unwrap();
        fake.panes("ansible-tui|%4|0||||job [job]\n");
        assert!(state.request(request("job.stop")).await.is_err());
        fake.panes("ansible-tui|%4|0||1||job [job]\n");
        state.request(request("job.stop")).await.unwrap();
        assert_eq!(fake.calls("send-keys"), 2);
    }

    #[tokio::test]
    async fn session_cleanup_identifies_old_panes_beyond_the_history_limit() {
        let temp = tempfile::tempdir().unwrap();
        let (state, fake) = tmux_state(temp.path());
        {
            let db = state.db.lock().unwrap();
            db.add_job("old", "old", "test").unwrap();
            db.set_job("old", "finished", Some("%4"), Some(0)).unwrap();
        }
        add_history(&state, 501);
        let recorded = |id: &str| {
            Ok(state
                .db
                .lock()
                .unwrap()
                .job(id)?
                .and_then(|job| job["pane"].as_str().map(str::to_string)))
        };
        for panes in [
            // A split inherits window options, but is not the idle pane itself.
            "1|%0|0|1|%0|Bereit\n1|%1|0|1||Bereit\n",
            "1|%0|0|1|%0|Bereit\n1|%1|0|1|%0|Bereit\n",
            // Sessions from older versions carry no pane identity.
            "1|%0|0|1||Bereit\n",
            "1|%9|1|||old [old]\n",
            "1|%4|1|||foreign\n",
            "1|%4|0|1||old [old]\n",
        ] {
            fake.panes(panes);
            runtime::cleanup_session(&state.cfg, recorded)
                .await
                .unwrap();
            assert_eq!(fake.calls("if-shell"), 0, "{panes}");
        }
        fake.panes("1|%0|0|1|%0|Bereit\n1|%4|1|||old [old]\n");
        runtime::cleanup_session(&state.cfg, recorded)
            .await
            .unwrap();
        assert_eq!(fake.calls("if-shell"), 1);
    }

    #[test]
    fn duplicate_limits_are_rejected_across_spellings() {
        let parse = |args: &[&str]| {
            let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
            control_limit(&args).map(|target| target.map(str::to_string))
        };
        assert_eq!(
            parse(&["--limit", "host-a"]).unwrap().as_deref(),
            Some("host-a")
        );
        assert_eq!(parse(&["--limit=host-a"]).unwrap(), None);
        assert!(parse(&["--limit", "host-a", "-l", "host-b"]).is_err());
        assert!(parse(&["--limit=host-a", "-lhost-b"]).is_err());
        assert!(parse(&["--limit", "-l", "host-b"]).is_err());
        assert_eq!(
            parse(&["--limit", "host-a", "--", "-l", "host-b"]).unwrap(),
            None
        );
    }

    #[test]
    fn compose_paths_stay_under_the_selected_host() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("a")).unwrap();
        fs::create_dir(root.join("b")).unwrap();
        fs::write(root.join("a/compose.yml"), "fixture").unwrap();
        fs::write(root.join("b/compose.yml"), "fixture").unwrap();
        symlink("compose.yml", root.join("a/local.yml")).unwrap();
        symlink("../b/compose.yml", root.join("a/remote.yml")).unwrap();
        symlink("a", root.join("alias")).unwrap();
        assert_eq!(
            compose_path(root, "a/local.yml").unwrap(),
            compose_path(root, "a/compose.yml").unwrap()
        );
        assert!(compose_path(root, "a/remote.yml").is_err());
        assert!(compose_path(root, "a/../b/compose.yml").is_err());
        assert!(compose_path(root, "alias/compose.yml").is_err());
    }
}
