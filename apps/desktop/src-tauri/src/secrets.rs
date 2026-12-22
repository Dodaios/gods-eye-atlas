use atlas_core::SecretStore;
use keyring::{Entry, Error};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SERVICE: &str = "gods-eye-atlas";
/// A locked keyring asks the person for a password; that must not happen for every request.
const ASK_AGAIN: Duration = Duration::from_secs(60);

struct Known {
    value: Option<String>,
    /// Set if reading failed.
    until: Option<Instant>,
}

/// Keys of data sources and AI providers, kept in the keyring of the operating system.
#[derive(Default)]
pub struct Keyring(Mutex<HashMap<String, Known>>);

impl SecretStore for Keyring {
    fn get(&self, name: &str) -> Option<String> {
        let mut known = self.0.lock().expect("secret lock");
        if let Some(k) = known.get(name)
            && k.until.is_none_or(|t| Instant::now() < t)
        {
            return k.value.clone();
        }
        let (value, until) = match Entry::new(SERVICE, name).and_then(|e| e.get_password()) {
            Ok(v) => (Some(v), None),
            Err(Error::NoEntry) => (None, None),
            Err(e) => {
                tracing::warn!("{name}: {} ({e})", explain(&e));
                (None, Some(Instant::now() + ASK_AGAIN))
            }
        };
        known.insert(name.to_owned(), Known { value: value.clone(), until });
        value
    }

    fn set(&self, name: &str, value: Option<&str>) -> Result<(), String> {
        let mut known = self.0.lock().expect("secret lock");
        let done = Entry::new(SERVICE, name).and_then(|e| match value {
            Some(v) => e.set_password(v),
            None => match e.delete_credential() {
                Err(Error::NoEntry) => Ok(()),
                other => other,
            },
        });
        done.map_err(|e| explain(&e))?;
        known.insert(name.to_owned(), Known { value: value.map(str::to_owned), until: None });
        Ok(())
    }

    fn describe(&self) -> &'static str {
        "the keyring of this computer"
    }
}

fn explain(e: &Error) -> String {
    match e {
        Error::NoDefaultStore => "this computer has no keyring that could keep the key. Install and unlock one, \
             such as GNOME Keyring or KWallet, then start the app again"
            .into(),
        Error::NoStorageAccess(_) => "the keyring of this computer stayed locked or refused access; unlock it and try again".into(),
        e => format!("the keyring of this computer did not answer as expected: {e}"),
    }
}
