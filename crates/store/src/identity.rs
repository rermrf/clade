//! Browser-only human decisions. Only public WebAuthn options leave the server.
use crate::project::work::Vote;
use crate::{
    Context, Error, Result, Store, approvals::Decision, audit, contains_nul, decode, has_holds,
    knowledge::hash, lock_workspace, refuse,
};
use clade_engine::{DocumentId, EventId, RunId, project::Purpose as WorkAction, workflow::Role};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use webauthn_rs::prelude::*;

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Register {
        account: EventId,
        invitation: String,
    },
    Login {
        account: EventId,
    },
    List {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<DocumentId>,
    },
    Detail {
        plan: DocumentId,
    },
    WorkList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<RunId>,
    },
    WorkDetail {
        order: RunId,
        action: WorkAction,
    },
    WorkDecide {
        request: Vote,
    },
    Release {
        request: crate::delivery::Vote,
    },
    Decide {
        request: Decision,
    },
    Finish {
        ceremony: EventId,
        credential: Value,
    },
    Logout {},
}

#[derive(Serialize, Deserialize)]
enum Purpose {
    Registration,
    Login,
    Decision(Decision),
    Work(Vote),
    Release(crate::delivery::Vote),
}

pub struct Response {
    pub body: Value,
    pub cookie: Option<String>,
}

fn response(body: Value) -> Response {
    Response { body, cookie: None }
}
fn secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
fn invalid<T>(_: T) -> Error {
    Error::Unauthorized
}

struct Person {
    name: String,
    handle: String,
    role: Role,
    key: Option<Passkey>,
    version: i64,
}

impl Store {
    pub fn check_browser(&mut self) -> Result<()> {
        if self.simulation {
            return Err(Error::ProfileMismatch);
        }
        let mut tx = Self::transaction(&mut self.client)?;
        lock_workspace(&mut tx, self.workspace.as_str(), false)?;
        tx.commit()?;
        Ok(())
    }
    /// Trusted local database administrator, never a path to a human decision.
    pub fn membership(&mut self, account: EventId, role: Option<Role>) -> Result<Value> {
        if self.simulation {
            return Err(Error::ProfileMismatch);
        }
        let ws = self.workspace.as_str();
        let mut tx = Self::transaction(&mut self.client)?;
        lock_workspace(&mut tx, ws, false)?;
        let account = account.as_str();
        let id = Uuid::new_v4().to_string();
        let mut result = json!({"account":account});
        if let Some(role) = role {
            let invite = secret();
            let duty = json!(role);
            if tx.execute("INSERT INTO clade.people(workspace,account,handle,duty,invitation,invite_until)
                VALUES($1,$2,$3,$4,$5,clock_timestamp()+interval '15 minutes')
                ON CONFLICT(workspace,account) DO UPDATE SET invitation=excluded.invitation,
                invite_until=excluded.invite_until, counter_version=clade.people.counter_version+1
                WHERE NOT clade.people.revoked AND clade.people.passkey IS NULL
                AND clade.people.duty=excluded.duty AND clade.people.invite_until<=clock_timestamp()",
                &[&ws,&account,&id,&duty.as_str().ok_or(Error::CorruptData)?,&hash(invite.as_bytes())])?!=1{return refuse("account_exists");}
            tx.execute(
                "DELETE FROM clade.ceremonies WHERE workspace=$1 AND account=$2",
                &[&ws, &account],
            )?;
            audit(
                &mut tx,
                ws,
                &id,
                &json!({"invite":account,"role":role}),
                &result,
            )?;
            result["invitation"] = json!(invite);
        } else {
            if tx.execute("UPDATE clade.people SET revoked=true,invitation=NULL WHERE workspace=$1 AND account=$2 AND NOT revoked",&[&ws,&account])?==0{return refuse("inactive_account");}
            tx.execute(
                "DELETE FROM clade.sessions WHERE workspace=$1 AND account=$2",
                &[&ws, &account],
            )?;
            tx.execute(
                "DELETE FROM clade.ceremonies WHERE workspace=$1 AND account=$2",
                &[&ws, &account],
            )?;
            audit(&mut tx, ws, &id, &json!({"revoke":account}), &result)?;
        }
        tx.commit()?;
        Ok(result)
    }

    fn preflight_vote(&mut self, input: &Request, origin: &str, session: &str) -> Result<()> {
        if !matches!(input, Request::WorkDecide { .. } | Request::Finish { .. }) {
            return Ok(());
        }
        let ws = self.workspace.as_str();
        let vote = match input {
            Request::WorkDecide { request } => json!(request),
            Request::Finish { ceremony, .. } => {
                let row=self.client.query_opt("SELECT purpose->'Work' FROM clade.ceremonies WHERE workspace=$1 AND ceremony=$2 AND browser=$3 AND origin=$4 AND expires>clock_timestamp()",&[&ws,&ceremony.as_str(),&session,&origin])?;
                let Some(v) = row.and_then(|r| r.get::<_, Option<Value>>(0)) else {
                    return Ok(());
                };
                v
            }
            _ => return Ok(()),
        };
        if vote["decision"]["action"] != "approve"
            || !matches!(
                vote["action"].as_str(),
                Some("merge" | "submit_pr" | "promote" | "rollback")
            )
        {
            return Ok(());
        }
        let row=self.client.query_opt("SELECT w.bundle->>'publication',p.account,p.duty FROM clade.work_orders w JOIN clade.sessions s USING(workspace) JOIN clade.people p USING(workspace,account) WHERE NOT p.revoked AND w.workspace=$1 AND s.origin=$2 AND s.token=$3 AND s.expires>clock_timestamp() AND w.digest=$4",&[&ws,&origin,&session,&vote["digest"].as_str()])?;
        if let Some(row) = row
            && let Some(reference) = row.get::<_, Option<String>>(0)
        {
            self.publication_preflight(
                decode(vote)?,
                &reference,
                row.get(1),
                decode(json!(row.get::<_, &str>(2)))?,
            )?;
        }
        Ok(())
    }
    pub fn browser(&mut self, origin: &str, cookie: &str, input: Request) -> Result<Response> {
        if self.simulation {
            return Err(Error::ProfileMismatch);
        }
        if contains_nul(&json!(input)) {
            return refuse("invalid_input");
        }
        let session = hash(cookie.as_bytes());
        // Observe external facts outside any authority transaction. The vote
        // still revalidates the identical signed target under the workspace lock.
        let external = self.preflight_vote(&input, origin, &session);
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        lock_workspace(&mut tx, ws, false)?;
        if let Err(e) = external {
            if let Request::Finish { ceremony, .. } = &input {
                tx.execute("DELETE FROM clade.ceremonies WHERE workspace=$1 AND ceremony=$2 AND browser=$3 AND origin=$4",&[&ws,&ceremony.as_str(),&session,&origin])?;
                audit(
                    &mut tx,
                    ws,
                    ceremony.as_str(),
                    &json!({"browser":"publication"}),
                    &json!({"error":"preflight_rejected"}),
                )?;
                tx.commit()?;
            }
            return Err(e);
        }
        let id = Uuid::new_v4().to_string();
        let mut ctx = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: &id,
        };
        let mut auth = Browser {
            origin,
            session,
            ctx: &mut ctx,
        };
        let reply = auth.dispatch(input)?;
        tx.commit()?;
        Ok(reply)
    }
}

struct Browser<'a, 'b, 'c> {
    origin: &'a str,
    session: String,
    ctx: &'a mut Context<'b, 'c>,
}

impl Browser<'_, '_, '_> {
    fn rp(&self) -> Result<Webauthn> {
        let url = Url::parse(self.origin).map_err(invalid)?;
        WebauthnBuilder::new("localhost", &url)
            .map_err(invalid)?
            .rp_name("Clade")
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(invalid)
    }

    fn person(&mut self, account: &str) -> Result<Person> {
        let row = self
            .ctx
            .tx
            .query_opt(
                "SELECT handle,duty,passkey,counter_version FROM clade.people
            WHERE workspace=$1 AND account=$2 AND NOT revoked FOR UPDATE",
                &[&self.ctx.workspace.as_str(), &account],
            )?
            .ok_or(Error::Unauthorized)?;
        Ok(Person {
            name: account.into(),
            handle: row.get(0),
            role: decode(json!(row.get::<_, String>(1)))?,
            key: row.get::<_, Option<Value>>(2).map(decode).transpose()?,
            version: row.get(3),
        })
    }

    fn member(&mut self) -> Result<Person> {
        let row=self.ctx.tx.query_opt("SELECT account FROM clade.sessions WHERE workspace=$1 AND token=$2 AND origin=$3 AND expires>clock_timestamp()",
            &[&self.ctx.workspace.as_str(),&self.session,&self.origin])?.ok_or(Error::Unauthorized)?;
        self.person(row.get(0))
    }

    fn dispatch(&mut self, input: Request) -> Result<Response> {
        let ws = self.ctx.workspace.as_str();
        if matches!(input, Request::Logout {}) {
            self.ctx.tx.execute(
                "DELETE FROM clade.sessions WHERE workspace=$1 AND token=$2",
                &[&ws, &self.session],
            )?;
            self.ctx.tx.execute(
                "DELETE FROM clade.ceremonies WHERE workspace=$1 AND browser=$2",
                &[&ws, &self.session],
            )?;
            return Ok(Response {
                body: json!({"logout":true}),
                cookie: Some(String::new()),
            });
        }
        if let Request::Finish {
            ceremony,
            credential,
        } = input
        {
            return self.finish(ceremony.as_str(), credential);
        }
        if has_holds(self.ctx.tx, ws)? {
            return Err(Error::Unauthorized);
        }
        let (person, purpose) = match input {
            Request::List { after } => {
                let who = self.member()?;
                let mut page = if who.role == Role::Release {
                    self.ctx.releases(after)?
                } else {
                    self.ctx.list_cards(who.role, after)?
                };
                page["workspace"] = json!(ws);
                page["account"] = json!(who.name);
                page["role"] = json!(who.role);
                return Ok(response(page));
            }
            Request::WorkList { after } => {
                let who = self.member()?;
                return Ok(response(self.ctx.work_list(&who.name, who.role, after)?));
            }
            Request::WorkDetail { order, action } => {
                let who = self.member()?;
                return Ok(response(self.ctx.work_status(
                    &order,
                    action,
                    None,
                    Some((&who.name, who.role)),
                )?));
            }
            Request::WorkDecide { request } => {
                let who = self.member()?;
                self.ctx.work_vote(&request, &who.name, who.role, None)?;
                (who, Purpose::Work(request))
            }
            Request::Detail { plan } => {
                let who = self.member()?;
                if who.role == Role::Release {
                    return Err(Error::Unauthorized);
                }
                return Ok(response(self.ctx.details(&plan, who.role)?));
            }
            Request::Register {
                account,
                invitation,
            } => {
                let person = self.person(account.as_str())?;
                if person.key.is_some() || self.ctx.tx.query_opt("SELECT 1 FROM clade.people WHERE workspace=$1 AND account=$2 AND invitation=$3 AND invite_until>clock_timestamp()",
                    &[&ws,&person.name,&hash(invitation.as_bytes())])?.is_none(){return Err(Error::Unauthorized);}
                (person, Purpose::Registration)
            }
            Request::Login { account } => (self.person(account.as_str())?, Purpose::Login),
            Request::Release { request } => {
                let person = self.member()?;
                self.ctx.release_vote(&request, person.role, None)?;
                (person, Purpose::Release(request))
            }
            Request::Decide { request } => {
                let person = self.member()?;
                self.ctx
                    .decision(&request, &person.name, person.role, None)?;
                (person, Purpose::Decision(request))
            }
            _ => return Err(Error::CorruptData),
        };
        self.begin(person, purpose)
    }

    fn begin(&mut self, who: Person, purpose: Purpose) -> Result<Response> {
        let ws = self.ctx.workspace.as_str();
        let tx = &mut self.ctx.tx;
        tx.execute(
            "DELETE FROM clade.ceremonies WHERE workspace=$1 AND expires<=clock_timestamp()",
            &[&ws],
        )?;
        tx.execute(
            "DELETE FROM clade.sessions WHERE workspace=$1 AND expires<=clock_timestamp()",
            &[&ws],
        )?;
        let counts=tx.query_one("SELECT count(*),count(*) FILTER(WHERE account=$2) FROM clade.ceremonies WHERE workspace=$1",&[&ws,&who.name])?;
        if counts.get::<_, i64>(0) >= 256 || counts.get::<_, i64>(1) >= 8 {
            return refuse("too_many_challenges");
        }
        let rp = self.rp()?;
        let (public, state) = if matches!(purpose, Purpose::Registration) {
            let uuid = Uuid::parse_str(&who.handle).map_err(invalid)?;
            let (public, state) = rp
                .start_passkey_registration(uuid, &who.name, &who.name, None)
                .map_err(invalid)?;
            (json!(public), json!(state))
        } else {
            let (public, state) = rp
                .start_passkey_authentication(&[who.key.ok_or(Error::Unauthorized)?])
                .map_err(invalid)?;
            (json!(public), json!(state))
        };
        // Login and enrolment each get a new pre-authentication cookie.
        let cookie = matches!(purpose, Purpose::Registration | Purpose::Login).then(secret);
        let browser = cookie
            .as_ref()
            .map(|s| hash(s.as_bytes()))
            .unwrap_or_else(|| self.session.clone());
        let deadline = match &purpose {
            Purpose::Work(v) => Some(v.expires_at),
            _ => None,
        };
        let id = self.ctx.request;
        self.ctx.tx.execute("INSERT INTO clade.ceremonies(workspace,ceremony,account,purpose,origin,browser,key_version,state,expires)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,least(clock_timestamp()+interval '120 seconds',to_timestamp($9::bigint/1000.0)))",
            &[&ws,&id,&who.name,&json!(purpose),&self.origin,&browser,&who.version,&state,&deadline])?;
        Ok(Response {
            body: json!({"ceremony":id,"options":public}),
            cookie,
        })
    }

    fn finish(&mut self, id: &str, credential: Value) -> Result<Response> {
        let ws = self.ctx.workspace.as_str();
        // Consume even a refused attempt. A database fault instead aborts the
        // transaction, including any credential update and workflow event.
        let row=self.ctx.tx.query_opt("DELETE FROM clade.ceremonies WHERE workspace=$1 AND ceremony=$2 AND browser=$3 AND origin=$4
            RETURNING account,purpose,key_version,state,expires>clock_timestamp()",
            &[&ws,&id,&self.session,&self.origin])?.ok_or(Error::Unauthorized)?;
        let account: String = row.get(0);
        let purpose: Purpose = decode(row.get(1))?;
        let operation = match &purpose {
            Purpose::Registration => "register",
            Purpose::Login => "login",
            Purpose::Decision(_) => "review",
            Purpose::Work(v) => v.purpose(),
            Purpose::Release(_) => "release",
        };
        self.ctx.tx.batch_execute("SAVEPOINT verify")?;
        let attempt = if !row.get::<_, bool>(4) || has_holds(self.ctx.tx, ws)? {
            Err(Error::Unauthorized)
        } else {
            self.verify(id, &account, purpose, row.get(2), row.get(3), credential)
        };
        let result = match attempt {
            Ok(reply) => reply,
            Err(error @ (Error::Unauthorized | Error::Refused(_))) => {
                self.ctx.tx.batch_execute("ROLLBACK TO SAVEPOINT verify")?;
                response(error.response())
            }
            Err(error) => return Err(error),
        };
        audit(
            self.ctx.tx,
            ws,
            id,
            &json!({"browser":operation,"account":account}),
            &result.body,
        )?;
        Ok(result)
    }

    fn verify(
        &mut self,
        id: &str,
        account: &str,
        purpose: Purpose,
        version: i64,
        state: Value,
        credential: Value,
    ) -> Result<Response> {
        let mut who = self.person(account)?;
        if who.version != version {
            return Err(Error::Unauthorized);
        }
        let rp = self.rp()?;
        let ws = self.ctx.workspace.as_str();
        let key = if matches!(purpose, Purpose::Registration) {
            let cred = serde_json::from_value(credential).map_err(invalid)?;
            let key = rp
                .finish_passkey_registration(&cred, &decode(state)?)
                .map_err(invalid)?;
            let bytes: &[u8] = key.cred_id().as_ref();
            if who.key.is_some()
                || self
                    .ctx
                    .tx
                    .query_opt(
                        "SELECT 1 FROM clade.people WHERE credential_id=$1",
                        &[&bytes],
                    )?
                    .is_some()
            {
                return Err(Error::Unauthorized);
            }
            if self.ctx.tx.execute("UPDATE clade.people SET credential_id=$3,invitation=NULL WHERE workspace=$1 AND account=$2 AND invite_until>clock_timestamp() AND invitation IS NOT NULL",
                &[&ws,&account,&bytes])?!=1{return Err(Error::Unauthorized);}
            key
        } else {
            let cred: PublicKeyCredential = serde_json::from_value(credential).map_err(invalid)?;
            let handle = Uuid::parse_str(&who.handle).map_err(invalid)?;
            if cred
                .get_user_unique_id()
                .is_some_and(|v| v != handle.as_bytes())
            {
                return Err(Error::Unauthorized);
            }
            let result = rp
                .finish_passkey_authentication(&cred, &decode(state)?)
                .map_err(invalid)?;
            if !result.user_verified() {
                return Err(Error::Unauthorized);
            }
            let mut key = who.key.take().ok_or(Error::Unauthorized)?;
            key.update_credential(&result).ok_or(Error::Unauthorized)?;
            key
        };
        if self.ctx.tx.execute("UPDATE clade.people SET passkey=$3,counter_version=counter_version+1 WHERE workspace=$1 AND account=$2 AND NOT revoked AND counter_version=$4",&[&ws,&account,&json!(key),&version])?!=1{return Err(Error::Unauthorized);}
        if let Purpose::Work(request) = purpose {
            let current = self.member()?;
            if current.handle != who.handle {
                return Err(Error::Unauthorized);
            }
            return Ok(response(self.ctx.work_vote(
                &request,
                account,
                current.role,
                Some(id),
            )?));
        }
        if let Purpose::Release(request) = purpose {
            let current = self.member()?;
            if current.handle != who.handle {
                return Err(Error::Unauthorized);
            }
            return Ok(response(self.ctx.release_vote(
                &request,
                current.role,
                Some((&current.handle, id)),
            )?));
        }
        if let Purpose::Decision(request) = purpose {
            let current = self.member()?;
            if current.handle != who.handle {
                return Err(Error::Unauthorized);
            }
            return Ok(response(self.ctx.decision(
                &request,
                account,
                current.role,
                Some((&current.handle, id)),
            )?));
        }
        let token = secret();
        self.ctx.tx.execute("INSERT INTO clade.sessions VALUES($1,$2,$3,$4,clock_timestamp()+interval '30 minutes')",
            &[&ws,&hash(token.as_bytes()),&account,&self.origin])?;
        Ok(Response {
            body: json!({"account":account,"role":who.role}),
            cookie: Some(token),
        })
    }
}
