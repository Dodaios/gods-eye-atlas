use std::collections::BTreeMap;
use std::sync::Mutex;

/// Where provider credentials live. They are written in, used for requests, and never read back by
/// any interface.
pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Option<String>;
    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String>;
    /// Shown to the operator, for example `the system keychain`.
    fn describe(&self) -> &'static str;
}

/// `ATLAS_SECRET_<NAME>`, or `ATLAS_SECRET_<NAME>_FILE` for mounted container secrets.
pub struct EnvSecrets;

impl SecretStore for EnvSecrets {
    fn get(&self, name: &str) -> Option<String> {
        let var = format!("ATLAS_SECRET_{}", name.to_ascii_uppercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
        let value = std::env::var(&var).ok().or_else(|| std::fs::read_to_string(std::env::var(format!("{var}_FILE")).ok()?).ok())?;
        Some(value.trim().to_owned()).filter(|v| !v.is_empty())
    }

    fn set(&self, _: &str, _: Option<&str>) -> Result<(), String> {
        Err("credentials of this server are set through its environment".into())
    }

    fn describe(&self) -> &'static str {
        "environment variables of the server"
    }
}

/// Forgets everything when the process ends.
#[derive(Default)]
pub struct MemorySecrets(Mutex<BTreeMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, name: &str) -> Option<String> {
        self.0.lock().expect("secret lock").get(name).cloned()
    }

    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let mut map = self.0.lock().expect("secret lock");
        match value {
            Some(v) => drop(map.insert(name.to_owned(), v.to_owned())),
            None => drop(map.remove(name)),
        }
        Ok(())
    }

    fn describe(&self) -> &'static str {
        "memory, until the program ends"
    }
}
