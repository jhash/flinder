use clap::{Args, Parser, Subcommand, ValueEnum};
use flinder_core::dates::{parse_date_spec, parse_nights};
use flinder_core::multi::{attach_stays, parse_leg, parse_stay};
use flinder_core::{
    Cabin, DateSpec, LegSpec, MultiCityQuery, Passengers, ReturnSpec, Stay, TripDates,
};
use flinder_engine::DEFAULT_MULTI_CITY_REQUESTS;

#[derive(Parser)]
#[command(name = "flinder", version, about = "Local flight price tracker")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    Search(SearchArgs),
    Multi(MultiArgs),
    Explore(ExploreArgs),
    Track(TrackArgs),
    List,
    History(HistoryArgs),
    Untrack(IdArgs),
    Check(CheckArgs),
    #[command(
        about = "Send a test notification and report whether Flinder.app or the osascript fallback delivered it"
    )]
    NotifyTest,
    Prefs {
        #[command(subcommand)]
        action: Option<PrefsAction>,
    },
    Serve {
        #[arg(long)]
        port: Option<u16>,
    },
    Mcp,
    #[command(
        about = "Generate a new bearer token for the HTTP MCP endpoint and save it to config.toml"
    )]
    McpToken,
    InstallAssets(InstallAssetsArgs),
    Schedule {
        #[command(subcommand)]
        action: ScheduleAction,
    },
    Web {
        #[command(subcommand)]
        action: WebAction,
    },
}

#[derive(Args)]
pub struct WhenArgs {
    #[arg(long, value_parser = parse_date_spec)]
    pub depart: DateSpec,
    #[arg(long = "return", value_parser = parse_date_spec, conflicts_with = "nights")]
    pub ret: Option<DateSpec>,
    #[arg(long, value_parser = parse_nights)]
    pub nights: Option<(u16, u16)>,
}

impl WhenArgs {
    pub fn trip_dates(&self) -> TripDates {
        let ret = match (&self.ret, self.nights) {
            (Some(spec), _) => Some(ReturnSpec::Dates(spec.clone())),
            (None, Some((min_nights, max_nights))) => Some(ReturnSpec::Length {
                min_nights,
                max_nights,
            }),
            (None, None) => None,
        };
        TripDates {
            depart: self.depart.clone(),
            ret,
            min_nights: None,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum CabinArg {
    Economy,
    PremiumEconomy,
    Business,
    First,
}

impl From<CabinArg> for Cabin {
    fn from(cabin: CabinArg) -> Self {
        match cabin {
            CabinArg::Economy => Cabin::Economy,
            CabinArg::PremiumEconomy => Cabin::PremiumEconomy,
            CabinArg::Business => Cabin::Business,
            CabinArg::First => Cabin::First,
        }
    }
}

#[derive(Args)]
pub struct SearchArgs {
    #[arg(value_name = "FROM_TO", num_args = 1..=2, required = true)]
    pub airports: Vec<String>,
    #[command(flatten)]
    pub when: WhenArgs,
    #[arg(long, value_enum, default_value = "economy")]
    pub cabin: CabinArg,
    #[command(flatten)]
    pub party: PartyArgs,
    #[arg(long, value_parser = parse_stop_limit, help = STOP_LIMIT_HELP)]
    pub max_stops: Option<u8>,
    #[arg(long)]
    pub json: bool,
}

const STOP_LIMIT_HELP: &str = "Most stops per leg, 0-2, as a hard limit (default: the max_stops preference, which widens when nothing fits)";

fn parse_stop_limit(text: &str) -> anyhow::Result<u8> {
    flinder_core::check_stop_limit(text.parse()?)
}

#[derive(Args)]
pub struct MultiArgs {
    #[arg(long = "leg", value_name = "FROM-TO@DATES", value_parser = parse_leg, required = true)]
    pub legs: Vec<LegSpec>,
    #[arg(long = "stay", value_name = "AIRPORT=NIGHTS", value_parser = parse_stay)]
    pub stays: Vec<(String, Stay)>,
    #[arg(long, value_enum, default_value = "economy")]
    pub cabin: CabinArg,
    #[command(flatten)]
    pub party: PartyArgs,
    #[arg(long, default_value_t = DEFAULT_MULTI_CITY_REQUESTS)]
    pub max_requests: usize,
    #[arg(long)]
    pub json: bool,
}

impl MultiArgs {
    pub fn query(&self, passengers: Passengers) -> anyhow::Result<MultiCityQuery> {
        let mut legs = self.legs.clone();
        attach_stays(&mut legs, self.stays.clone())?;
        let query = MultiCityQuery {
            legs,
            cabin: self.cabin.into(),
            passengers: passengers.validated()?,
        };
        query.validate()?;
        Ok(query)
    }
}

#[derive(Args)]
pub struct PartyArgs {
    #[arg(long, help = "Adult passengers, 1-9 (default from prefs)")]
    pub adults: Option<u8>,
    #[arg(long, help = "Child passengers (default from prefs)")]
    pub children: Option<u8>,
}

#[derive(Args)]
pub struct ExploreArgs {
    #[command(flatten)]
    pub when: WhenArgs,
    #[arg(long)]
    pub max_price: Option<i64>,
    #[command(flatten)]
    pub party: PartyArgs,
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct TrackArgs {
    pub to: String,
    #[command(flatten)]
    pub when: WhenArgs,
    #[arg(long)]
    pub from: Option<String>,
    #[arg(long)]
    pub name: Option<String>,
    #[arg(long)]
    pub target: Option<i64>,
    #[command(flatten)]
    pub party: PartyArgs,
    #[arg(long, value_parser = parse_stop_limit, help = STOP_LIMIT_HELP)]
    pub max_stops: Option<u8>,
}

#[derive(Args)]
pub struct InstallAssetsArgs {
    #[arg(long, default_value = "target/site")]
    pub from: std::path::PathBuf,
}

#[derive(Args)]
pub struct IdArgs {
    pub id: i64,
}

#[derive(Args)]
pub struct HistoryArgs {
    pub id: i64,
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct CheckArgs {
    #[arg(long)]
    pub force: bool,
}

#[derive(Subcommand)]
pub enum PrefsAction {
    Show,
    Set { key: String, value: String },
    Reset,
}

#[derive(Subcommand)]
pub enum ScheduleAction {
    Install,
    Uninstall,
    Status,
}

#[derive(Subcommand)]
pub enum WebAction {
    Install,
    Uninstall,
    Status,
    Restart,
}
