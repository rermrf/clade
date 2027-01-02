//! PostgreSQL boundary for the fixed Clade workflow.
#![forbid(unsafe_code)]

mod approvals;
pub mod delivery;
mod devices;
mod documents;
pub mod identity;
mod import;
mod knowledge;
mod lance;
mod legacy;
mod model;
pub mod project;
mod ranking;
mod runs;
mod search;
pub mod service;
#[cfg(feature = "simulation")]
mod simulation;

use clade_engine::{EventId, WorkspaceId};
use postgres::{Client, IsolationLevel, NoTls, Transaction};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{env, time::Duration};

use legacy::Task;
pub use model::{Mutation, Query, Request, SourceFile};

#[derive(Debug)]
pub enum Error {
    Configuration,
    SimulationDisabled,
    ProfileMismatch,
    Unauthorized,
    Database,
    CorruptData,
    Refused(Value),
}

impl Error {
    pub fn response(self) -> Value {
        let code = match self {
            Self::Configuration => "invalid_configuration",
            Self::SimulationDisabled => "simulation_disabled",
            Self::ProfileMismatch => "profile_mismatch",
            Self::Unauthorized => "unauthorized",
            Self::Database => "database_error",
            Self::CorruptData => "corrupt_data",
            Self::Refused(reason) => return reason,
        };
        json!({"error":code})
    }
}

impl From<postgres::Error> for Error {
    fn from(_: postgres::Error) -> Self {
        // Provider diagnostics may contain SQL, user data or connection details.
        Self::Database
    }
}

type Result<T> = std::result::Result<T, Error>;

fn refuse<T>(code: &str) -> Result<T> {
    Err(Error::Refused(json!({"error":code})))
}

// PostgreSQL text and jsonb cannot contain the Unicode null character.
fn contains_nul(value: &Value) -> bool {
    match value {
        Value::String(s) => s.contains('\0'),
        Value::Array(items) => items.iter().any(contains_nul),
        Value::Object(map) => map.values().any(contains_nul),
        _ => false,
    }
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| Error::CorruptData)
}

fn sql_number(number: u64) -> Result<i64> {
    i64::try_from(number).map_err(|_| Error::Refused(json!({"error":"out_of_range"})))
}

enum Write {
    Apply(Request),
    Project(project::Request),
    Work(EventId),
}

const STORAGE_VERSION: i32 = 14;
pub use project::work::baselines::Command as BaselineCommand;
pub use project::work::publication::Command as PublicationCommand;

pub struct Store {
    client: Client,
    workspace: WorkspaceId,
    simulation: bool,
}

fn setting(name: &str) -> Result<String> {
    env::var(name)
        .ok()
        .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
        .ok_or(Error::Configuration)
}

fn profile() -> Result<bool> {
    match env::var("CLADE_PROFILE").as_deref() {
        Err(env::VarError::NotPresent) | Ok("production") => Ok(false),
        Ok("simulation") if cfg!(feature = "simulation") => Ok(true),
        Ok("simulation") => Err(Error::SimulationDisabled),
        _ => Err(Error::Configuration),
    }
}

fn check_installation(tx: &mut Transaction<'_>, simulation: bool, migrating: bool) -> Result<i32> {
    let row = tx.query_one(
        "SELECT version, simulation FROM clade.installation WHERE singleton",
        &[],
    )?;
    let storage = row.get::<_, i32>(0);
    if !(storage == STORAGE_VERSION || (migrating && (1..STORAGE_VERSION).contains(&storage)))
        || row.get::<_, bool>(1) != simulation
    {
        return Err(Error::ProfileMismatch);
    }
    Ok(storage)
}

fn lock_workspace(tx: &mut Transaction<'_>, ws: &str, simulation: bool) -> Result<()> {
    lock_gate(tx, ws, simulation, false)
}
// Only exact pending queries and reconciliation of existing dispatches may
// cross a closed gate. This never authorizes preparing or sending an action.
fn lock_gate(tx: &mut Transaction<'_>, ws: &str, simulation: bool, check_only: bool) -> Result<()> {
    check_installation(tx, simulation, false)?;
    lock_owner(tx, ws)?;
    if check_only
        && tx
            .query_opt(
                "SELECT FROM clade.snapshot_gate WHERE workspace=$1 AND frozen",
                &[&ws],
            )?
            .is_some()
    {
        return Ok(());
    }
    if tx.query_opt("SELECT 1 FROM clade.snapshot_gate g JOIN pg_database d ON d.oid=g.database_oid AND d.datname=g.database_name WHERE g.workspace=$1 AND NOT g.frozen AND d.datname=current_database()",&[&ws])?.is_none(){return refuse("recovery_required");}
    Ok(())
}

fn lock_owner(tx: &mut Transaction<'_>, ws: &str) -> Result<()> {
    // Serialise all authority changes, including the introduction of a rule
    // that an older run did not know existed. Never hold across provider I/O.
    if tx.query_opt("SELECT 1 FROM clade.workspaces WHERE workspace=$1 AND owner_name=current_user FOR UPDATE", &[&ws])?.is_none() {
        return Err(Error::Unauthorized);
    }
    Ok(())
}

fn has_holds(tx: &mut Transaction<'_>, ws: &str) -> Result<bool> {
    Ok(tx
        .query_opt(
            "SELECT 1 FROM clade.repository_holds WHERE workspace=$1 LIMIT 1",
            &[&ws],
        )?
        .is_some())
}

impl Store {
    // A SELECT FOR UPDATE on an unchanged workspace row does not refresh a
    // repeatable-read snapshot. Every statement after waiting must see the winner.
    fn transaction(client: &mut Client) -> Result<Transaction<'_>> {
        Ok(client
            .build_transaction()
            .isolation_level(IsolationLevel::ReadCommitted)
            .start()?)
    }

    /// Only local PostgreSQL is supported in this milestone.
    pub fn connect() -> Result<Self> {
        let simulation = profile()?;
        let workspace = setting("CLADE_WORKSPACE")?
            .try_into()
            .map_err(|_| Error::Configuration)?;
        let port = setting("CLADE_PG_PORT")?
            .parse()
            .map_err(|_| Error::Configuration)?;
        let client = Client::configure()
            .host("127.0.0.1")
            .port(port)
            .user(&setting("CLADE_PG_USER")?)
            .dbname(&setting("CLADE_PG_DATABASE")?)
            .password(setting("CLADE_PG_PASSWORD")?)
            .connect_timeout(Duration::from_secs(5))
            .options("-c statement_timeout=10000 -c lock_timeout=5000 -c search_path=pg_catalog")
            .connect(NoTls)?;
        Ok(Self {
            client,
            workspace,
            simulation,
        })
    }

    pub fn migrate(&mut self) -> Result<Value> {
        let mut tx = Self::transaction(&mut self.client)?;
        tx.query_one("SELECT pg_advisory_xact_lock(802661301)", &[])?;
        let present: bool = tx
            .query_one("SELECT to_regnamespace('clade') IS NOT NULL", &[])?
            .get(0);
        if !present {
            tx.batch_execute(include_str!("../migrations/001.sql"))?;
            tx.execute(
                "INSERT INTO clade.installation VALUES(true,1,$1)",
                &[&self.simulation],
            )?;
            #[cfg(feature = "simulation")]
            if self.simulation {
                tx.batch_execute(include_str!("../migrations/simulation.sql"))?;
            }
        }
        let storage = check_installation(&mut tx, self.simulation, true)?;
        let ws = self.workspace.as_str();
        tx.execute(
            "INSERT INTO clade.workspaces(workspace) VALUES ($1) ON CONFLICT DO NOTHING",
            &[&ws],
        )?;
        lock_owner(&mut tx, ws)?;
        if storage == 1 {
            knowledge::migrate(&mut tx)?;
        }
        if storage < 3 {
            tx.batch_execute(include_str!("../migrations/003.sql"))?;
        }
        if storage < 4 {
            tx.batch_execute(include_str!("../migrations/004.sql"))?;
        }
        if storage < 5 {
            tx.batch_execute(include_str!("../migrations/005.sql"))?;
        }
        if storage < 6 {
            tx.batch_execute(include_str!("../migrations/006.sql"))?;
        }
        if storage < 7 {
            tx.batch_execute(include_str!("../migrations/007.sql"))?;
        }
        if storage < 8 {
            tx.batch_execute(include_str!("../migrations/008.sql"))?;
        }
        if storage < 9 {
            tx.batch_execute(include_str!("../migrations/009.sql"))?;
        }
        if storage < 10 {
            tx.batch_execute(include_str!("../migrations/010.sql"))?;
        }
        if storage < 11 {
            tx.batch_execute(include_str!("../migrations/011.sql"))?;
        }
        if storage < 12 {
            tx.batch_execute(include_str!("../migrations/012.sql"))?;
        }
        if storage < 13 {
            tx.batch_execute(include_str!("../migrations/013.sql"))?;
        }
        if storage < 14 {
            tx.batch_execute(include_str!("../migrations/014.sql"))?;
        }
        check_installation(&mut tx, self.simulation, false)?;
        tx.commit()?;
        Ok(
            json!({"version":1, "knowledge_version":2, "storage_version":STORAGE_VERSION, "simulation":self.simulation, "workspace":ws}),
        )
    }

    pub fn query(&mut self, query: Query) -> Result<Value> {
        if contains_nul(&json!(query)) {
            return refuse("invalid_input");
        }
        if let Query::Search {
            term,
            mode,
            context,
        } = query
        {
            return self.search(term, mode, context);
        }
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        lock_gate(
            &mut tx,
            ws,
            self.simulation,
            matches!(query, Query::Pending { .. }),
        )?;
        let mut ctx = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: "",
        };
        // Mixed-resource projections cannot be redacted reliably in this milestone.
        if matches!(
            query,
            Query::Audit { .. }
                | Query::Inspect { .. }
                | Query::Review { .. }
                | Query::Pending { .. }
                | Query::Delivery { .. }
                | Query::Execution { .. }
                | Query::Devices { .. }
        ) && has_holds(ctx.tx, ws)?
        {
            return Err(Error::Unauthorized);
        }
        let result = match query {
            Query::Pending { after } => ctx.pending_list(after)?,
            Query::Delivery { run } => ctx.delivery_status(&run)?,
            Query::Execution { run } => ctx.execution_status(&run)?,
            Query::Devices { after } => ctx.devices(after)?,
            Query::Review { plan } => ctx.review_status(&plan)?,
            Query::Outline { document } => ctx.read(document, None)?,
            Query::Read { document, sid } => ctx.read(document, Some(sid))?,
            Query::Export { document } => ctx.export(document)?,
            Query::Comments { id, after } => ctx.comments(id, after)?,
            Query::Lineage { document } => ctx.lineage(document)?,
            Query::Search { .. } => return Err(Error::CorruptData),
            Query::Ideas { term } => ctx.ideas(&term)?,
            Query::Show { document } => ctx.show(&document)?,
            Query::Context { repository, path } => {
                let mut result = json!({"rules":ctx.rules(&repository,&path)?});
                let items = ctx.appendices(&repository, &path)?;
                if !items.is_empty() {
                    result["as_built"] = json!(items);
                }
                result
            }
            Query::Inspect { run } => ctx.inspect(&run)?,
            Query::Audit { after } => {
                let rows = tx.query("SELECT to_jsonb(a) FROM clade.audit a WHERE workspace=$1 AND seq>$2 ORDER BY seq LIMIT 50", &[&ws, &sql_number(after)?])?;
                json!({"events":rows.iter().map(|r|r.get::<_,Value>(0)).collect::<Vec<_>>()})
            }
        };
        tx.commit()?;
        Ok(result)
    }

    pub fn apply(&mut self, request: Request) -> Result<Value> {
        if contains_nul(&json!(request)) {
            return refuse("invalid_input");
        }
        self.write(Write::Apply(request))
    }

    pub fn work(&mut self, request: EventId) -> Result<Value> {
        if !self.simulation {
            return Err(Error::SimulationDisabled);
        }
        self.write(Write::Work(request))
    }

    fn write(&mut self, command: Write) -> Result<Value> {
        let build = if let Write::Apply(Request {
            request_id,
            command: Mutation::Reindex {},
        }) = &command
        {
            match self.prepare_index(request_id.as_str()) {
                Ok(build) => build.map(Ok),
                Err(e @ Error::Refused(_)) => Some(Err(e)),
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        lock_workspace(&mut tx, ws, self.simulation)?;
        // No cached write, review or delivery may bypass a repository hold.
        let limited = has_holds(&mut tx, ws)?;
        if limited
            && !matches!(
                command,
                Write::Apply(Request {
                    command: Mutation::Reindex {},
                    ..
                })
            )
        {
            return Err(Error::Unauthorized);
        }
        // A changed file after preview must not end up in the inbox or audit
        // (including on a refused confirmation). Only store its fingerprint.
        let (key, payload) = match &command {
            Write::Apply(Request {
                request_id,
                command: Mutation::Import { files, digest },
            }) => {
                let bytes = serde_json::to_vec(files).map_err(|_| Error::CorruptData)?;
                (
                    request_id.as_str().to_owned(),
                    json!({"op":"import", "digest":digest, "input_sha256":knowledge::hash(&bytes)}),
                )
            }
            Write::Apply(r) => (r.request_id.as_str().to_owned(), json!(r.command)),
            Write::Work(id) => (id.as_str().to_owned(), Value::Null),
            Write::Project(r) => {
                let actor: String = tx.query_one("SELECT current_user::text", &[])?.get(0);
                // ':' is outside EventId's alphabet; no legacy caller can alias this key.
                let key = format!(
                    "{}:{}:{}",
                    r.protocol(),
                    knowledge::hash(actor.as_bytes()),
                    r.id().as_str()
                );
                (key, r.inbox(&actor)?)
            }
        };
        let request = key.as_str();
        if let Some(row) = tx.query_opt(
            "SELECT payload,result,i.access_epoch=w.access_epoch FROM clade.inbox i
             JOIN clade.workspaces w USING(workspace) WHERE workspace=$1 AND request_id=$2",
            &[&ws, &request],
        )? {
            if row.get::<_, Value>(0) == payload {
                let original: Value = row.get(1);
                if limited && !row.get::<_, bool>(2) {
                    return Err(Error::Unauthorized);
                }
                return Ok(original);
            }
            let result = json!({"error":"request_id_conflict"});
            audit(&mut tx, ws, request, &json!({"conflict":payload}), &result)?;
            tx.commit()?;
            return Ok(result);
        }
        let mut event = payload.clone();
        let mut job = None;
        #[cfg(feature = "simulation")]
        let mut send = None;
        tx.batch_execute("SAVEPOINT business")?;
        let mut ctx = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request,
        };
        let outcome = if let Some(build) = build {
            build.and_then(|b| ctx.activate(b))
        } else if let Write::Apply(input) = command {
            ctx.mutate(input.command)
        } else if let Write::Project(input) = command {
            ctx.write_project(input)
        } else {
            let row = ctx.tx.query_opt("SELECT id,task,cause FROM clade.outbox WHERE workspace=$1 AND result IS NULL ORDER BY id LIMIT 1 FOR UPDATE", &[&ws])?;
            if let Some(row) = row {
                let number: i64 = row.get(0);
                job = Some(number);
                let task: Task = decode(row.get(1))?;
                event = json!({"job":number,"task":task,"cause":row.get::<_,String>(2)});
                #[cfg(feature = "simulation")]
                {
                    ctx.process(task, number, &mut send)
                }
                #[cfg(not(feature = "simulation"))]
                {
                    Err(Error::SimulationDisabled)
                }
            } else {
                event = json!({"worker":"idle"});
                Ok(json!({"idle":true}))
            }
        };
        let result = match outcome {
            Ok(result) => {
                ctx.settle_tests()?;
                result
            }
            Err(Error::Refused(result)) => {
                tx.batch_execute("ROLLBACK TO SAVEPOINT business")?;
                #[cfg(feature = "simulation")]
                {
                    send = None;
                }
                result
            }
            Err(error) => return Err(error),
        };
        if let Some(job) = job {
            tx.execute(
                "UPDATE clade.outbox SET result=$3,completed_by=$4 WHERE workspace=$1 AND id=$2",
                &[&ws, &job, &result, &request],
            )?;
        }
        tx.execute(
            "INSERT INTO clade.inbox(workspace,request_id,payload,result,access_epoch)
             SELECT workspace,$2,$3,$4,access_epoch FROM clade.workspaces WHERE workspace=$1",
            &[&ws, &request, &payload, &result],
        )?;
        audit(&mut tx, ws, request, &event, &result)?;
        tx.commit()?;
        #[cfg(feature = "simulation")]
        if let Some(target) = send {
            // Only the transaction that first recorded the dispatch may send.
            // A crash anywhere from here leaves a durable, query-only check.
            simulation::merge(&mut self.client, ws, &target)?;
        }
        Ok(result)
    }
}

fn audit(
    tx: &mut Transaction<'_>,
    ws: &str,
    id: &str,
    event: &Value,
    result: &Value,
) -> Result<()> {
    tx.execute(
        "INSERT INTO clade.audit(workspace,request_id,event,result) VALUES($1,$2,$3,$4)",
        &[&ws, &id, &event, &result],
    )?;
    Ok(())
}

struct Context<'a, 'db> {
    tx: &'a mut Transaction<'db>,
    workspace: &'a WorkspaceId,
    request: &'a str,
}

impl Context<'_, '_> {
    fn enqueue(&mut self, task: Task) -> Result<()> {
        self.tx.execute(
            "INSERT INTO clade.outbox(workspace,cause,task) VALUES($1,$2,$3)",
            &[&self.workspace.as_str(), &self.request, &json!(task)],
        )?;
        Ok(())
    }
}
