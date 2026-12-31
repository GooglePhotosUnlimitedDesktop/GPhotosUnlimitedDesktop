use crate::error::HubError;
use crate::governed::{Governed, LaneSlot, Lanes, lanes};
use crate::sync::SyncSlot;
use async_trait::async_trait;
use domain::{AccountId, AccountSettings, GlobalSettings, Profile};
use photos_client::{Credential, GooglePhotos, HttpOptions, PhotosApi, Signal};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;
use storage::{Db, SecretVault};
use tokio::sync::{Notify, broadcast};
use transfer_engine::{CacheBudget, CacheLimits, Control, Disk, Halt, Hint};

/// Where the application keeps its files.
#[derive(Clone, Debug)]
pub struct Paths {
    pub data: PathBuf,
}

impl Paths {
    pub fn database(&self) -> PathBuf {
        self.data.join("library.db")
    }

    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }

    pub fn default_cache(&self) -> PathBuf {
        self.data.join("cache")
    }
}

/// Waiting times. Tests shorten them.
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// First pause between two looks at the server's state.
    pub poll: Duration,
    /// How many times to look before giving up.
    pub polls: u32,
    /// How long details that the server reads from a file may take to appear.
    pub late: Duration,
    /// First delay before a failed transfer runs again.
    pub requeue: Duration,
    /// How long a file must be untouched before it is uploaded.
    pub quiet_for: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(3),
            polls: 8,
            late: Duration::from_secs(3 * 60 * 60),
            requeue: Duration::from_secs(10),
            quiet_for: Duration::from_secs(5),
        }
    }
}

/// Creates clients. The seam where another protocol implementation, or a fake
/// for tests, takes the place of the real service.
#[async_trait]
pub trait Connector: Send + Sync {
    /// Exchanges what the user pasted for an address and a secret to store.
    async fn sign_in(&self, token: &str, options: &HttpOptions) -> Result<(String, String), HubError>;
    fn connect(&self, secret: &str, options: HttpOptions) -> Result<Arc<dyn PhotosApi>, HubError>;
}

pub struct GoogleConnector;

#[async_trait]
impl Connector for GoogleConnector {
    async fn sign_in(&self, token: &str, options: &HttpOptions) -> Result<(String, String), HubError> {
        let credential = if token.contains("androidId=") {
            Credential::parse(token)?
        } else {
            photos_client::exchange_setup_token(token, options).await?
        };
        let secret = serde_json::to_string(&credential).map_err(|_| HubError::Refused("invalid_token"))?;
        Ok((credential.email().to_owned(), secret))
    }

    fn connect(&self, secret: &str, options: HttpOptions) -> Result<Arc<dyn PhotosApi>, HubError> {
        let credential: Credential = serde_json::from_str(secret).map_err(|_| HubError::NotSignedIn)?;
        Ok(Arc::new(GooglePhotos::new(credential, options)?))
    }
}

/// Something the user should know about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub account: Option<AccountId>,
    pub code: &'static str,
    pub subject: String,
}

/// Tells listeners what to read again. Events carry no state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Accounts,
    Settings,
    Library(AccountId),
    Transfers,
    Backup,
    Notice(Notice),
}

/// Momentary numbers of the transfer engine.
#[derive(Clone, Debug, Default)]
pub struct Live {
    /// Bytes since the start, so a listener can derive the speed.
    pub uploaded: u64,
    pub downloaded: u64,
    pub cache_in_use: u64,
    pub running: Vec<Running>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Running {
    pub id: i64,
    /// Bytes of the current stage.
    pub done: u64,
    pub expected: u64,
    /// Time without any progress.
    pub quiet_for: Duration,
    /// Only waiting for time to pass.
    pub parked: bool,
}

pub(crate) struct Slot {
    pub lanes: LaneSlot,
    pub sync: Arc<SyncSlot>,
    /// Held by the one recovery that tries out unproven options.
    pub trial: Arc<tokio::sync::Mutex<()>>,
    pub trial_item: Option<String>,
    /// Serializes album creation so a title is created once.
    pub albums: Arc<tokio::sync::Mutex<HashMap<String, String>>>,
    client: Option<Arc<dyn PhotosApi>>,
}

/// Owner, kind and controls of a transfer in progress.
pub(crate) type RunningJob = (AccountId, domain::TransferKind, Arc<Control>);

pub struct Hub {
    pub(crate) db: Db,
    pub(crate) paths: Paths,
    pub(crate) tuning: Tuning,
    pub(crate) cache: Arc<CacheBudget>,
    pub(crate) running: Mutex<HashMap<i64, RunningJob>>,
    pub(crate) wake: Notify,
    pub(crate) rescan: Notify,
    /// Ends a sign-in that waits for the browser.
    pub(crate) give_up: Notify,
    vault: Arc<dyn SecretVault>,
    connector: Arc<dyn Connector>,
    settings: RwLock<GlobalSettings>,
    global_lanes: Arc<Lanes>,
    slots: Mutex<HashMap<AccountId, Slot>>,
    events: broadcast::Sender<Event>,
    closing: Mutex<bool>,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cache_limits(settings: &GlobalSettings) -> CacheLimits {
    CacheLimits {
        total: settings.cache_limit_bytes,
        batch: settings.batch_limit_bytes,
        reserve: settings.free_space_reserve,
        allow_oversized_alone: settings.allow_oversized_alone,
    }
}

/// Free space of the disk that holds, or will hold, `path`.
pub(crate) fn free_space(path: &Path) -> Option<u64> {
    path.ancestors().find(|p| p.exists()).and_then(|p| fs4::available_space(p).ok())
}

pub(crate) fn disk_space(path: &Path) -> Option<Disk> {
    let existing = path.ancestors().find(|p| p.exists())?;
    Some(Disk { free: fs4::available_space(existing).ok()?, total: fs4::total_space(existing).ok()? })
}

impl Hub {
    /// Opens the database and prepares the engine. Nothing runs before
    /// [`Hub::start`].
    pub fn open(paths: Paths, vault: Arc<dyn SecretVault>, connector: Arc<dyn Connector>, tuning: Tuning) -> Result<Arc<Self>, HubError> {
        std::fs::create_dir_all(&paths.data)?;
        let db = Db::open(&paths.database())?;
        let settings: GlobalSettings = db.value("global")?.unwrap_or_default();
        db.requeue_interrupted()?;
        let cache_dir = settings.cache_dir.clone().unwrap_or_else(|| paths.default_cache());
        let measured = Arc::new(Mutex::new(cache_dir));
        let cache = CacheBudget::new(cache_limits(&settings), {
            let measured = measured.clone();
            move || disk_space(&locked(&measured))
        });
        Ok(Arc::new(Self {
            db,
            paths,
            tuning,
            cache,
            running: Mutex::default(),
            wake: Notify::new(),
            rescan: Notify::new(),
            give_up: Notify::new(),
            vault,
            connector,
            global_lanes: Lanes::new(&settings.limits),
            settings: RwLock::new(settings),
            slots: Mutex::default(),
            events: broadcast::channel(1024).0,
            closing: Mutex::new(false),
        }))
    }

    /// Starts the queue, the backup schedule and a first refresh of every
    /// account. Must be called inside a Tokio runtime.
    pub fn start(self: &Arc<Self>) {
        tokio::spawn(self.clone().run_queue());
        tokio::spawn(self.clone().run_backups());
        let hub = self.clone();
        tokio::task::spawn_blocking(move || hub.forget_browser_sessions());
        let hub = self.clone();
        tokio::spawn(async move {
            for profile in hub.profiles().unwrap_or_default().into_iter().filter(|p| !p.needs_sign_in) {
                let _ = hub.refresh(&profile.id).await;
            }
        });
    }

    /// Stops running transfers in an orderly way; they continue next time.
    pub async fn shutdown(&self) {
        *locked(&self.closing) = true;
        self.stop_browser_sign_in();
        for (_, _, control) in locked(&self.running).values() {
            control.halt(Halt::Shutdown);
        }
        for _ in 0..100 {
            if locked(&self.running).is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub(crate) fn is_closing(&self) -> bool {
        *locked(&self.closing)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub(crate) fn emit(&self, event: Event) {
        // Nobody listening is fine.
        let _ = self.events.send(event);
    }

    pub(crate) fn notice(&self, account: Option<&AccountId>, code: &'static str, subject: impl Into<String>) {
        self.emit(Event::Notice(Notice { account: account.cloned(), code, subject: subject.into() }));
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn settings(&self) -> GlobalSettings {
        self.settings.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.settings().cache_dir.unwrap_or_else(|| self.paths.default_cache())
    }

    /// Saves the settings and applies them to transfers that already run.
    pub fn update_settings(&self, change: impl FnOnce(&mut GlobalSettings)) -> Result<(), HubError> {
        let settings = {
            let mut current = self.settings.write().unwrap_or_else(PoisonError::into_inner);
            let mut next = current.clone();
            change(&mut next);
            self.db.set_value("global", &next)?;
            if next.proxy != current.proxy {
                locked(&self.slots).values_mut().for_each(|slot| slot.client = None);
                // Another route may be treated differently: try again first.
                for profile in self.db.profiles()? {
                    self.db.set_validation(&profile.id, None)?;
                }
            }
            if next.limits != current.limits {
                self.global_lanes.apply(&next.limits);
            }
            *current = next.clone();
            next
        };
        self.cache.set_limits(cache_limits(&settings));
        self.wake.notify_one();
        self.emit(Event::Settings);
        Ok(())
    }

    pub fn account_settings(&self, account: &AccountId) -> Result<AccountSettings, HubError> {
        Ok(self.db.account_settings(account)?)
    }

    pub fn update_account_settings(&self, account: &AccountId, change: impl FnOnce(&mut AccountSettings)) -> Result<(), HubError> {
        let mut settings = self.db.account_settings(account)?;
        change(&mut settings);
        self.db.set_account_settings(account, &settings)?;
        self.with_slot(account, |slot| self.assign_lanes(slot, &settings));
        self.wake.notify_one();
        self.emit(Event::Settings);
        Ok(())
    }

    fn assign_lanes(&self, slot: &Slot, settings: &AccountSettings) {
        let mut current = slot.lanes.write().unwrap_or_else(PoisonError::into_inner);
        match &settings.limits {
            None => *current = self.global_lanes.clone(),
            Some(limits) if Arc::ptr_eq(&current, &self.global_lanes) => *current = Lanes::new(limits),
            Some(limits) => current.apply(limits),
        }
    }

    pub(crate) fn with_slot<T>(&self, account: &AccountId, read: impl FnOnce(&mut Slot) -> T) -> T {
        let settings = self.db.account_settings(account).unwrap_or_default();
        let mut slots = locked(&self.slots);
        let slot = slots.entry(account.clone()).or_insert_with(|| {
            let slot = Slot {
                lanes: Arc::new(RwLock::new(self.global_lanes.clone())),
                sync: Arc::default(),
                trial: Arc::default(),
                trial_item: None,
                albums: Arc::default(),
                client: None,
            };
            self.assign_lanes(&slot, &settings);
            slot
        });
        read(slot)
    }

    pub(crate) fn lanes(&self, account: &AccountId) -> Arc<Lanes> {
        self.with_slot(account, |slot| lanes(&slot.lanes))
    }

    fn http_options(&self, lane_slot: Option<LaneSlot>) -> HttpOptions {
        let on_signal = lane_slot.map(|slot| -> photos_client::SignalHandler {
            Arc::new(move |signal| {
                lanes(&slot).report(match signal {
                    Signal::RateLimited => Hint::RateLimited,
                    Signal::ServerError | Signal::NetworkError => Hint::Trouble,
                });
            })
        });
        HttpOptions { proxy: self.settings().proxy, on_signal, ..Default::default() }
    }

    /// Client of one account. It can only act on that account.
    pub(crate) fn api(&self, account: &AccountId) -> Result<Arc<dyn PhotosApi>, HubError> {
        if let Some(client) = self.with_slot(account, |slot| slot.client.clone()) {
            return Ok(client);
        }
        let secret = self.vault.load(account)?.ok_or(HubError::NotSignedIn)?;
        let lane_slot = self.with_slot(account, |slot| slot.lanes.clone());
        let api = self.connector.connect(&secret, self.http_options(Some(lane_slot.clone())))?;
        if api.account() != account {
            return Err(HubError::Refused("account_mismatch"));
        }
        let client: Arc<dyn PhotosApi> = Arc::new(Governed { api, lanes: lane_slot });
        self.with_slot(account, |slot| slot.client = Some(client.clone()));
        Ok(client)
    }

    pub fn profiles(&self) -> Result<Vec<Profile>, HubError> {
        Ok(self.db.profiles()?)
    }

    /// Signs in, proves that the credential works and stores it in the
    /// system's credential store.
    pub async fn sign_in(self: &Arc<Self>, token: &str) -> Result<Profile, HubError> {
        let options = self.http_options(None);
        let (email, secret) = self.connector.sign_in(token, &options).await?;
        let account = AccountId::from_email(&email);
        self.connector.connect(&secret, options)?.validate().await?;
        self.vault.store(&account, &secret)?;
        let profile = self.db.add_profile(&email)?;
        // A new session has proven nothing yet.
        self.db.set_validation(&account, None)?;
        self.with_slot(&account, |slot| slot.client = None);
        self.emit(Event::Accounts);
        let hub = self.clone();
        tokio::spawn(async move { hub.refresh(&account).await });
        Ok(profile)
    }

    /// Removes the account, its credential and its local data. The remote
    /// library and local originals are not touched.
    pub async fn remove_account(&self, account: &AccountId) -> Result<(), HubError> {
        let controls: Vec<_> = locked(&self.running).values().filter(|(owner, ..)| owner == account).map(|(.., c)| c.clone()).collect();
        controls.iter().for_each(|control| control.halt(Halt::Cancel));
        for _ in 0..200 {
            if !locked(&self.running).values().any(|(owner, ..)| owner == account) {
                self.vault.delete(account)?;
                self.db.remove_profile(account)?;
                locked(&self.slots).remove(account);
                let cache = self.cache_dir().join(account.as_str());
                if cache.exists() {
                    std::fs::remove_dir_all(cache)?;
                }
                self.rescan.notify_one();
                self.emit(Event::Accounts);
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err(HubError::Refused("account_busy"))
    }

    pub fn rename_account(&self, account: &AccountId, name: &str) -> Result<(), HubError> {
        if name.trim().is_empty() {
            return Err(HubError::Refused("name_empty"));
        }
        self.db.rename_profile(account, name)?;
        self.emit(Event::Accounts);
        Ok(())
    }

    pub fn set_default_account(&self, account: &AccountId) -> Result<(), HubError> {
        self.db.set_default_profile(account)?;
        self.emit(Event::Accounts);
        Ok(())
    }

    /// Records that Google refused the stored sign-in and stops the account.
    pub(crate) fn sign_in_expired(&self, account: &AccountId) {
        if self.db.set_needs_sign_in(account, true).is_ok() {
            self.with_slot(account, |slot| slot.client = None);
            let _ = self.db.set_validation(account, None);
            let _ = self.db.pause_queued(account, "sign_in_required");
            self.notice(Some(account), "sign_in_required", "");
            self.emit(Event::Accounts);
        }
    }

    pub fn live(&self) -> Live {
        let mut lanes = vec![self.global_lanes.clone()];
        for slot in locked(&self.slots).values() {
            let own = crate::governed::lanes(&slot.lanes);
            if !lanes.iter().any(|known| Arc::ptr_eq(known, &own)) {
                lanes.push(own);
            }
        }
        let running = locked(&self.running);
        Live {
            uploaded: lanes.iter().map(|l| l.upload_speed.total()).sum(),
            downloaded: lanes.iter().map(|l| l.download_speed.total()).sum(),
            cache_in_use: self.cache.in_use(),
            running: running
                .iter()
                .map(|(id, (.., control))| {
                    let (done, expected) = control.progress();
                    Running { id: *id, done, expected, quiet_for: control.quiet_for(), parked: control.is_parked() }
                })
                .collect(),
        }
    }
}
