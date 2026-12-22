use crate::{Atlas, AtlasError, Result, Viewer, checked_text, new_id};
use argon2::password_hash::phc::PasswordHash;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use atlas_domain::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

/// Who is calling. Every interface resolves a request to exactly one of these before anything else.
#[derive(Debug, Clone, PartialEq)]
pub enum Caller {
    /// The person at this device; there is no account in local use.
    Operator,
    User(User),
    Key(ApiKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Read,
    BoardsRead,
    BoardsWrite,
    MissionsRead,
    MissionsWrite,
    CallTools,
    UseAi,
    Export,
    Administer,
}

impl Permission {
    /// The scope that gives an API key this right.
    fn scope(self) -> Scope {
        match self {
            Permission::Read => Scope::DataRead,
            Permission::BoardsRead => Scope::BoardsRead,
            Permission::BoardsWrite => Scope::BoardsWrite,
            Permission::MissionsRead => Scope::MissionsRead,
            Permission::MissionsWrite => Scope::MissionsWrite,
            Permission::CallTools => Scope::ToolsCall,
            Permission::UseAi => Scope::AiUse,
            Permission::Export => Scope::Export,
            Permission::Administer => Scope::Admin,
        }
    }
}

impl Caller {
    pub fn name(&self) -> String {
        match self {
            Caller::Operator => "operator".into(),
            Caller::User(u) => format!("user:{}", u.name),
            Caller::Key(k) => format!("key:{}", k.name),
        }
    }

    /// What to remember of the caller of something that goes on by itself.
    pub fn owner(&self) -> Owner {
        match self {
            Caller::Operator => Owner::Operator,
            Caller::User(u) => Owner::User(u.id.clone()),
            Caller::Key(k) => Owner::Key(k.id.clone()),
        }
    }

    pub fn viewer(&self) -> Viewer {
        let v = match self {
            Caller::Operator => Viewer::OPERATOR,
            Caller::User(u) if u.role == Role::Admin => Viewer::OPERATOR,
            Caller::User(_) => Viewer::new(Audience::Member),
            Caller::Key(k) => Viewer {
                source_ids: Some(k.source_ids.clone()),
                boards: k.scopes.contains(&Scope::BoardsRead),
                missions: k.scopes.contains(&Scope::MissionsRead),
                administration: k.scopes.contains(&Scope::Admin),
                ..Viewer::new(Audience::ApiClient)
            },
        };
        Viewer { identity: Some(self.owner()), ..v }
    }

    pub fn may(&self, p: Permission) -> bool {
        match self {
            Caller::Operator => true,
            Caller::User(u) => match u.role {
                Role::Admin => true,
                Role::Analyst => p != Permission::Administer,
                Role::Viewer => matches!(p, Permission::Read | Permission::BoardsRead | Permission::MissionsRead),
            },
            Caller::Key(k) => k.scopes.contains(&p.scope()),
        }
    }

    pub fn require(&self, p: Permission) -> Result<()> {
        if self.may(p) {
            return Ok(());
        }
        let scope = serde_json::to_value(p.scope()).unwrap_or_default();
        Err(AtlasError::Forbidden(format!("{} lacks the right `{}`", self.name(), scope.as_str().unwrap_or_default())))
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewApiKey {
    pub name: String,
    pub scopes: Vec<Scope>,
    /// Sources this key may read; an empty list grants none.
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default = "sixty")]
    pub requests_per_minute: u32,
    /// Days until the key expires; `null` never expires.
    #[serde(default)]
    pub expires_in_days: Option<u32>,
}

fn sixty() -> u32 {
    60
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NewUser {
    pub name: String,
    pub password: String,
    pub role: Role,
}

/// A created key or session with its secret, which is shown exactly once.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Issued<T> {
    pub item: T,
    pub secret: String,
}

const MIN_PASSWORD: usize = 12;
const SESSION_DAYS: i64 = 14;

/// 256 random bits as text.
pub(crate) fn random_secret() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| AtlasError::Internal(format!("no randomness: {e}")))?;
    Ok(hex(&b))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// A plain digest is enough here because the input has 256 random bits; passwords use Argon2id.
fn digest(secret: &str) -> String {
    hex(&Sha256::digest(secret.as_bytes()))
}

impl Atlas {
    pub fn api_keys(&self) -> Result<Vec<ApiKey>> {
        Ok(self.0.db.api_keys()?)
    }

    pub fn create_api_key(&self, n: NewApiKey, actor: &str) -> Result<Issued<ApiKey>> {
        if n.scopes.is_empty() {
            return Err(AtlasError::Invalid("choose at least one scope".into()));
        }
        for s in &n.source_ids {
            self.descriptor(s)?.policy.permits(Audience::ApiClient)?;
        }
        let now = self.now();
        self.issue(
            ApiKey {
                id: new_id("key"),
                name: checked_text("the name", &n.name, 80)?,
                prefix: String::new(),
                scopes: n.scopes,
                source_ids: n.source_ids,
                requests_per_minute: n.requests_per_minute.clamp(1, 6000),
                created_at: now,
                expires_at: n.expires_in_days.map(|d| now + Duration::days(i64::from(d.clamp(1, 3650)))),
                revoked_at: None,
                last_used_at: None,
                rotated_from: None,
            },
            "create_key",
            actor,
        )
    }

    fn issue(&self, mut k: ApiKey, operation: &str, actor: &str) -> Result<Issued<ApiKey>> {
        let secret = format!("atlas_{}", random_secret()?);
        k.prefix = secret[..12].to_owned();
        match &k.rotated_from {
            Some(old) if operation == "rotate_key" => self.0.db.rotate_api_key(old, &k, &digest(&secret), self.now())?,
            _ => self.0.db.create_api_key(&k, &digest(&secret))?,
        }
        self.log_system(actor, operation, &format!("API key “{}” ({}…) created", k.name, k.prefix));
        Ok(Issued { item: k, secret })
    }

    /// Issues a successor with the same rights and ends the old key at once.
    pub fn rotate_api_key(&self, id: &str, actor: &str) -> Result<Issued<ApiKey>> {
        let old = self.0.db.api_key(id)?;
        if old.revoked_at.is_some() {
            return Err(AtlasError::Conflict("a revoked key cannot be rotated".into()));
        }
        let now = self.now();
        let life = old.expires_at.map(|e| e - old.created_at);
        let next = ApiKey {
            id: new_id("key"),
            created_at: now,
            expires_at: life.map(|l| now + l),
            last_used_at: None,
            rotated_from: Some(old.id.clone()),
            ..old
        };
        // All at once: the old key ends, the new one begins, and its missions go on with it.
        self.issue(next, "rotate_key", actor)
    }

    pub fn revoke_api_key(&self, id: &str, actor: &str) -> Result<ApiKey> {
        let ended = self.0.db.revoke_api_key(id, self.now())?;
        let k = self.0.db.api_key(id)?;
        if ended {
            self.log_system(actor, "revoke_key", &format!("API key “{}” ({}…) revoked", k.name, k.prefix));
        }
        Ok(k)
    }

    /// Looks the key up on every request, so revoking takes effect with the next one.
    pub fn authenticate_key(&self, secret: &str) -> Result<ApiKey> {
        let refuse = || AtlasError::Forbidden("the API key is unknown, expired or revoked".into());
        let now = self.now();
        let k = self.0.db.api_key_by_hash(&digest(secret))?.ok_or_else(refuse)?;
        if !is_valid(&k, now) {
            return Err(refuse());
        }
        if k.last_used_at.is_none_or(|t| now - t > Duration::minutes(1)) {
            self.0.db.touch_api_key(&k.id, now)?;
        }
        Ok(k)
    }

    /// The caller behind something that goes on by itself, with the rights they have now.
    pub(crate) fn caller_of(&self, owner: &Owner) -> Result<Caller> {
        match owner {
            Owner::Operator => Ok(Caller::Operator),
            Owner::User(id) => {
                let user = self.0.db.users()?.into_iter().find(|u| &u.id == id);
                user.map(Caller::User).ok_or_else(|| AtlasError::Forbidden("the person who started this no longer has an account".into()))
            }
            Owner::Key(id) => {
                let key = self.0.db.api_key(id)?;
                if !is_valid(&key, self.now()) {
                    return Err(AtlasError::Forbidden("the API key that started this is expired or revoked".into()));
                }
                Ok(Caller::Key(key))
            }
        }
    }

    pub fn users(&self) -> Result<Vec<User>> {
        Ok(self.0.db.users()?)
    }

    pub fn create_user(&self, n: NewUser, actor: &str) -> Result<User> {
        let name = checked_text("the name", &n.name, 60)?;
        if self.0.db.user_with_hash(&name)?.is_some() {
            return Err(AtlasError::Conflict(format!("the name {name} is taken")));
        }
        let user = User { id: new_id("user"), name, role: n.role, created_at: self.now() };
        self.0.db.put_user(&user, &hash_password(&n.password)?)?;
        self.log_system(actor, "create_user", &format!("User “{}” created as {:?}", user.name, user.role));
        Ok(user)
    }

    pub fn set_password(&self, name: &str, password: &str, actor: &str) -> Result<()> {
        let (user, _) = self.0.db.user_with_hash(name)?.ok_or_else(|| AtlasError::NotFound(format!("user {name}")))?;
        self.0.db.put_user(&user, &hash_password(password)?)?;
        self.log_system(actor, "set_password", &format!("Password of “{name}” changed; all sessions ended"));
        Ok(())
    }

    pub fn delete_user(&self, id: &str, actor: &str) -> Result<()> {
        let users = self.0.db.users()?;
        let user = users.iter().find(|u| u.id == id).ok_or_else(|| AtlasError::NotFound("user".into()))?;
        if user.role == Role::Admin && users.iter().filter(|u| u.role == Role::Admin).count() == 1 {
            return Err(AtlasError::Conflict("the last administrator cannot be removed".into()));
        }
        self.0.db.delete_user(id)?;
        self.log_system(actor, "delete_user", &format!("User “{}” removed", user.name));
        Ok(())
    }

    /// Returns a session secret for the cookie. Slow on purpose; run it where blocking is fine.
    pub fn sign_in(&self, name: &str, password: &str) -> Result<Issued<User>> {
        let found = self.0.db.user_with_hash(name.trim())?;
        // Unknown names take as long as wrong passwords, so names cannot be guessed by timing.
        static UNKNOWN: LazyLock<String> = LazyLock::new(|| hash_password("a password nobody can use").unwrap_or_default());
        let hash = found.as_ref().map_or(UNKNOWN.as_str(), |f| f.1.as_str());
        let valid = PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok());
        let Some((user, _)) = found.filter(|_| valid) else {
            return Err(AtlasError::Forbidden("name or password is wrong".into()));
        };
        let (secret, now) = (random_secret()?, self.now());
        self.0.db.create_session(&digest(&secret), &user.id, now + Duration::days(SESSION_DAYS), now)?;
        Ok(Issued { item: user, secret })
    }

    pub fn session_user(&self, secret: &str) -> Result<Option<User>> {
        Ok(self.0.db.session_user(&digest(secret), self.now())?)
    }

    pub fn sign_out(&self, secret: &str) -> Result<()> {
        Ok(self.0.db.delete_session(&digest(secret))?)
    }
}

fn is_valid(k: &ApiKey, now: Timestamp) -> bool {
    k.revoked_at.is_none() && k.expires_at.is_none_or(|e| e > now)
}

fn hash_password(p: &str) -> Result<String> {
    if p.chars().count() < MIN_PASSWORD {
        return Err(AtlasError::Invalid(format!("the password needs at least {MIN_PASSWORD} characters")));
    }
    let hash = Argon2::default().hash_password(p.as_bytes()).map_err(|e| AtlasError::Internal(e.to_string()))?;
    Ok(hash.to_string())
}
