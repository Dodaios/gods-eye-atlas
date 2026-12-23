//! An installation filled by imitated providers, for browser tests and for trying the interface
//! without the internet. Every source is marked as simulated, everywhere it appears.

mod provider;

use atlas_api::{Mode, Server};
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use atlas_core::domain::*;
use atlas_core::{Atlas, Clock, MapServers, MemorySecrets, NewUser, Options, SimClock, SystemClock, Viewer};
use atlas_mcp::http_routes;
use chrono::{Duration, DurationRound};
use clap::Parser;
use provider::Provider;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "127.0.0.1:8790")]
    addr: SocketAddr,
    #[arg(long, default_value = "apps/web/dist")]
    web_dir: PathBuf,
    /// Keeps the clock at this time, for pictures that can be compared.
    #[arg(long)]
    at: Option<Timestamp>,
    /// Keeps the installation in this folder instead of throwing it away.
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Asks for a sign-in: `admin`, `analyst` and `viewer`, all with the password `correct horse battery`.
    #[arg(long)]
    shared: bool,
    /// Also writes the files of the public website here once the sources have delivered.
    #[arg(long)]
    publish: Option<PathBuf>,
}

/// The real connector with a label that says what its data is worth.
struct Simulated<C> {
    descriptor: SourceDescriptor,
    inner: C,
}

fn simulated(inner: impl Connector + 'static) -> Arc<dyn Connector> {
    let mut descriptor = inner.descriptor().clone();
    // Invented data needs nobody's permission.
    (descriptor.simulated, descriptor.lifecycle) = (true, Lifecycle::Pilot);
    // Nobody has to be spared here, and tests ask again right after a failure.
    descriptor.min_interval_secs = 0;
    descriptor.license.attribution = format!("Simulated data in the format of: {}", descriptor.provider);
    Arc::new(Simulated { descriptor, inner })
}

#[async_trait]
impl<C: Connector> Connector for Simulated<C> {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        self.inner.fetch(ctx).await
    }

    async fn fetch_area(&self, ctx: &FetchContext, area: BBox) -> Result<FetchOutcome, ConnectorError> {
        self.inner.fetch_area(ctx, area).await
    }
}

/// A smooth invented weather field; the real source delivers GRIB files of a few hundred kilobytes.
struct Sky(SourceDescriptor);

#[async_trait]
impl Connector for Sky {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.0
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let issued = ctx.now.duration_trunc(Duration::hours(6)).map_err(ConnectorError::schema)?;
        let mut grids = Vec::new();
        for ahead in [0, 6, 12, 24] {
            let valid_at = issued + Duration::hours(ahead);
            let t = valid_at.timestamp() as f32 / 86_400.0;
            let wave = move |lon: f32, lat: f32, k: f32| {
                ((lon * k).to_radians() + t * 0.9 + (lat / 9.0).sin()).sin() * (lat.to_radians() * 2.0).sin().abs()
            };
            let mut field = |metric: &str, label: &str, unit: &str, f: &dyn Fn(f32, f32) -> f32| {
                let values = (0..181)
                    .flat_map(|y| (0..361).map(move |x| (x as f32 - 180.0, 90.0 - y as f32)))
                    .map(|(lon, lat)| f(lon, lat))
                    .collect();
                grids.push(Grid {
                    source_id: self.0.id.clone(),
                    metric: metric.into(),
                    label: label.into(),
                    unit: unit.into(),
                    issued,
                    valid_at,
                    width: 361,
                    height: 181,
                    bbox: BBox::WORLD,
                    values,
                });
            };
            let east = move |lon: f32, lat: f32| -9.0 * (lat.to_radians() * 3.0).cos() + 6.0 * wave(lon, lat, 5.0);
            let north = move |lon: f32, lat: f32| 8.0 * wave(lon + 20.0, lat, 4.0);
            field("temperature_2m", "Temperature 2 m above ground", "°C", &|lon, lat| {
                29.0 - 0.012 * (lat + 8.0) * (lat + 8.0) + 5.0 * wave(lon, lat, 3.0)
            });
            field("pressure_msl", "Air pressure at mean sea level", "hPa", &|lon, lat| 1013.0 + 17.0 * wave(lon, lat, 4.0));
            field("precipitation_rate", "Precipitation rate", "mm/h", &|lon, lat| (wave(lon, lat, 6.0) * 7.0 - 3.5).max(0.0));
            field("wind_u_10m", "Wind towards the east, 10 m above ground", "m/s", &east);
            field("wind_v_10m", "Wind towards the north, 10 m above ground", "m/s", &north);
            field("wind_speed_10m", "Wind speed 10 m above ground", "m/s", &|lon, lat| east(lon, lat).hypot(north(lon, lat)));
        }
        Ok(FetchOutcome::Updated(Batch { grids, data_timestamp: Some(issued), ..Default::default() }))
    }
}

/// Two invented cameras of a river authority, with pictures that nobody could take for real ones.
struct Cameras {
    descriptor: SourceDescriptor,
    base: String,
}

impl Cameras {
    fn boxed(base: &str, id: &str, title: &str, lifecycle: Lifecycle) -> Arc<dyn Connector> {
        let mut d = atlas_connector_cameras::FinlandRoadCameras::default().descriptor().clone();
        (d.id, d.name, d.provider) = (id.into(), title.into(), "The invented authority of Lab".into());
        (d.layers[0].id, d.layers[0].title) = (id.into(), title.into());
        (d.hosts, d.simulated, d.lifecycle) = (vec!["127.0.0.1".into()], true, lifecycle);
        d.license.attribution = "Simulated cameras".into();
        d.known_limitations = vec!["Whoever shows these pictures to others has to ask the authority of Lab first.".into()];
        d.coverage = Coverage { description: "The Rhine at Kaub".into(), bbox: BBox { west: 7.0, south: 49.5, east: 8.5, north: 50.5 } };
        Arc::new(Cameras { descriptor: d, base: base.to_owned() })
    }
}

#[async_trait]
impl Connector for Cameras {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let id = &self.descriptor.id;
        let picture = |n: u8| format!("{}/camera/{n}.png", self.base);
        let camera = |key: &str, title: &str, position| Record {
            geometry: Some(Geometry::Point(position)),
            ..Record::new(id.as_str(), key, kinds::CAMERA, title, ctx.now, ctx.now).with_attr("picture_url", picture(1))
        };
        let north = if id == "lab-cameras" { 0.0 } else { 0.06 };
        let records = vec![
            camera("ferry", "Ferry landing, Lab", [7.75, 50.10 + north]).with_attr("views", serde_json::json!([picture(1), picture(2)])),
            camera("bridge", "Bridge, Lab", [7.80, 50.06 + north]),
        ];
        Ok(FetchOutcome::Updated(Batch { records, complete: true, data_timestamp: Some(ctx.now), ..Default::default() }))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let clock: Arc<dyn Clock> = match args.at {
        Some(t) => SimClock::new(t),
        None => Arc::new(SystemClock),
    };
    let providers = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", providers.local_addr()?);
    tokio::spawn(axum::serve(providers, Provider::new(clock.clone()).router()).into_future());

    let host = "127.0.0.1";
    let watch = atlas_connector_pegelonline::DEFAULT_WATCH;
    let mut sky = atlas_connector_noaa_gfs::NoaaGfs::default().descriptor().clone();
    (sky.simulated, sky.license.attribution) = (true, "Simulated weather".into());
    let connectors = vec![
        simulated(atlas_connector_usgs::UsgsEarthquakes::with_base_url(&format!("{base}/usgs"), host)),
        simulated(atlas_connector_pegelonline::WaterLevels::with_base_url(&format!("{base}/pegel"), host, watch)),
        simulated(atlas_connector_pegelonline::WaterForecasts::with_base_url(&format!("{base}/pegel"), host, watch)),
        simulated(atlas_connector_avinor::AvinorFlights::with_base_url(&format!("{base}/avinor"), host, &["OSL"])),
        simulated(atlas_connector_dwd_uvi::DwdUvIndex::with_url(&format!("{base}/dwd/uvi.json"), host)),
        Arc::new(Sky(sky)) as Arc<dyn Connector>,
        simulated(atlas_connector_aircraft::WorldAircraft::with_base_url(&format!("{base}/opensky"), host)),
        simulated(atlas_connector_aircraft::NearbyAircraft::with_base_url(&format!("{base}/adsb"), host)),
        Cameras::boxed(&base, "lab-cameras", "River cameras", Lifecycle::Pilot),
        Cameras::boxed(&base, "ask-cameras", "Cameras with conditions", Lifecycle::RequiresReview),
    ];
    let listener = tokio::net::TcpListener::bind(args.addr).await?;
    let addr = listener.local_addr()?;
    let temporary = tempfile::tempdir()?;
    let dir = args.data_dir.unwrap_or_else(|| temporary.path().to_owned());
    let options = Options {
        clock,
        secrets: Arc::new(MemorySecrets::default()),
        connectors,
        map_servers: MapServers { streets: format!("{base}/streets"), satellite: format!("{base}/satellite") },
        ..Options::new(&dir)
    };
    let atlas = Atlas::open(options)?;
    let mode = if args.shared {
        if atlas.users()?.is_empty() {
            for (name, role) in [("admin", Role::Admin), ("analyst", Role::Analyst), ("viewer", Role::Viewer)] {
                atlas.create_user(NewUser { name: name.into(), password: "correct horse battery".into(), role }, "lab")?;
            }
        }
        Mode::SelfHosted { public_url: format!("http://{addr}") }
    } else {
        Mode::Local { token: None }
    };
    let all = atlas.sources(&Viewer::OPERATOR)?.into_iter();
    let ids: Vec<String> = all.filter(|s| s.status.enabled && s.descriptor.on_demand.is_none()).map(|s| s.descriptor.id).collect();
    for id in ids {
        if let Err(e) = atlas.refresh(&id).await {
            eprintln!("{id}: {e}");
        }
    }
    if let Some(dir) = args.publish {
        atlas.publish(&dir)?;
    }
    tokio::spawn({
        let atlas = atlas.clone();
        async move { atlas.run(std::future::pending()).await }
    });
    let router = Server::new(atlas.clone(), mode, Some(args.web_dir)).service(http_routes(atlas));
    println!("atlas http://{} providers {base}", addr);
    axum::serve(listener, router).await?;
    Ok(())
}
