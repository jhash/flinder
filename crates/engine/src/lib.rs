pub mod alerts;
pub mod cheapest_days;
pub mod check;
pub mod config;
pub mod explore;
pub mod insights;
pub mod multi;
pub mod notify;
pub mod prefs_edit;
pub mod search;
pub mod slots;
#[cfg(feature = "testing")]
pub mod testing;
pub mod trip_view;

use std::path::PathBuf;
use std::sync::Arc;

use flinder_core::FareSource;
use flinder_sources::{GoogleFlights, HttpClient, Travelpayouts};
use flinder_store::Store;

pub use alerts::{AlertEvent, AlertRule, evaluate};
pub use cheapest_days::CheapestDay;
pub use check::{CheckMode, CheckReport};
pub use config::Config;
pub use explore::{CacheMatch, ExploreHit, ExploreRequest};
pub use insights::{HistoryInsights, observed_price, price_level};
pub use multi::{DEFAULT_MULTI_CITY_REQUESTS, LegResult, MultiCityOutcome, MultiCityPlan};
pub use notify::{Delivery, FALLBACK_FIX, MacNotifier, Notification, Notifier, RecordingNotifier};
pub use search::{
    PairPlan, PairResult, SearchOutcome, SearchProgress, SearchRequest, best_google_url, best_pair,
};
pub use slots::slot_for;
pub use trip_view::{LatestBest, latest_best};

pub struct Engine {
    pub store: Store,
    pub google: Arc<dyn FareSource>,
    pub calendar: Option<Arc<dyn FareSource>>,
    pub config: Config,
    pub lock_dir: PathBuf,
    pub(crate) matrix_cache: cheapest_days::MatrixCache,
}

impl Engine {
    pub fn new(
        store: Store,
        google: Arc<dyn FareSource>,
        calendar: Option<Arc<dyn FareSource>>,
        config: Config,
    ) -> Self {
        Self {
            store,
            google,
            calendar,
            config,
            lock_dir: Config::home_dir(),
            matrix_cache: cheapest_days::MatrixCache::default(),
        }
    }

    pub async fn from_config(config: Config) -> anyhow::Result<Self> {
        let store = Store::open(&Config::db_path()).await?;
        let http = HttpClient::new()?;
        let google: Arc<dyn FareSource> = Arc::new(GoogleFlights::new(http.clone()));
        let calendar = config.travelpayouts_token.as_ref().map(|token| {
            Arc::new(Travelpayouts::new(http.clone(), Some(token.clone()))) as Arc<dyn FareSource>
        });
        Ok(Self::new(store, google, calendar, config))
    }
}
