//! PostgreSQL boundary for the fixed Clade workflow.
#![forbid(unsafe_code)]

mod documents;
mod model;
mod runs;
#[cfg(feature = "simulation")]
mod simulation;

use clade_engine::{EventId, WorkspaceId};
use postgres::{Client, IsolationLevel, NoTls, Transaction};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{env, time::Duration};

use model::Task;
pub use model::{Mutation, Query, Request};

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

fn check_installation(tx: &mut Transaction<'_>, simulation: bool) -> Result<()> {
    let row = tx.query_one(
        "SELECT version, simulation FROM clade.installation WHERE singleton",
        &[],
    )?;
    if row.get::<_, i32>(0) != 1 || row.get::<_, bool>(1) != simulation {
        return Err(Error::ProfileMismatch);
    }
    Ok(())
}

fn lock_workspace(tx: &mut Transaction<'_>, ws: &str, simulation: bool) -> Result<()> {
    check_installation(tx, simulation)?;
    // Serialise all authority changes, including the introduction of a rule
    // that an older run did not know existed. Never hold across provider I/O.
    if tx.query_opt("SELECT 1 FROM clade.workspaces WHERE workspace=$1 AND owner_name=current_user FOR UPDATE", &[&ws])?.is_none() {
        return Err(Error::Unauthorized);
    }
    Ok(())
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
        check_installation(&mut tx, self.simulation)?;
        let ws = self.workspace.as_str();
        tx.execute(
            "INSERT INTO clade.workspaces(workspace) VALUES ($1) ON CONFLICT DO NOTHING",
            &[&ws],
        )?;
        lock_workspace(&mut tx, ws, self.simulation)?;
        tx.commit()?;
        Ok(json!({"version":1, "simulation":self.simulation, "workspace":ws}))
    }

    pub fn query(&mut self, query: Query) -> Result<Value> {
        if contains_nul(&json!(query)) {
            return refuse("invalid_input");
        }
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        lock_workspace(&mut tx, ws, self.simulation)?;
        let mut ctx = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: "",
        };
        let result = match query {
            Query::Ideas { term } => ctx.ideas(&term)?,
            Query::Show { document } => ctx.show(&document)?,
            Query::Context { repository, path } => json!({"rules":ctx.rules(&repository,&path)?}),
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
        self.write(request.request_id, Some(request.command))
    }

    pub fn work(&mut self, request: EventId) -> Result<Value> {
        if !self.simulation {
            return Err(Error::SimulationDisabled);
        }
        self.write(request, None)
    }

    fn write(&mut self, id: EventId, command: Option<Mutation>) -> Result<Value> {
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        let request = id.as_str();
        lock_workspace(&mut tx, ws, self.simulation)?;
        let payload = json!(command);
        if let Some(row) = tx.query_opt(
            "SELECT payload,result FROM clade.inbox WHERE workspace=$1 AND request_id=$2",
            &[&ws, &request],
        )? {
            if row.get::<_, Value>(0) == payload {
                return Ok(row.get(1));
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
        let outcome = if let Some(input) = command {
            ctx.mutate(input)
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
            Ok(result) => result,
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
            "INSERT INTO clade.inbox VALUES ($1,$2,$3,$4)",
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
