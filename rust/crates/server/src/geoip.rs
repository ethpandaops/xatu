use std::{collections::HashMap, net::IpAddr, path::Path, sync::LazyLock};

use anyhow::{Result, anyhow, bail};
use maxminddb::Reader;
use prometheus::CounterVec;
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::server_meta::Geo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Precision {
    #[default]
    Full,
    City,
    Country,
    Continent,
    None,
}

impl Precision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::City => "city",
            Self::Country => "country",
            Self::Continent => "continent",
            Self::None => "none",
        }
    }
}

impl Serialize for Precision {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

impl<'de> Deserialize<'de> for Precision {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        match s.to_lowercase().as_str() {
            "full" | "" => Ok(Self::Full),
            "city" => Ok(Self::City),
            "country" => Ok(Self::Country),
            "continent" => Ok(Self::Continent),
            "none" => Ok(Self::None),
            _ => Err(serde::de::Error::custom(format!("invalid precision value: {s}"))),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LookupResult {
    pub country_code: String,
    pub country_name: String,
    pub continent_code: String,
    pub city_name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub autonomous_system_number: u32,
    pub autonomous_system_organization: String,
}

impl LookupResult {
    pub fn to_geo(&self, include_asn: bool) -> Geo {
        let mut geo = Geo {
            city: self.city_name.clone(),
            country: self.country_name.clone(),
            country_code: self.country_code.clone(),
            continent_code: self.continent_code.clone(),
            latitude: self.latitude,
            longitude: self.longitude,
            ..Default::default()
        };
        if include_asn {
            geo.autonomous_system_number = self.autonomous_system_number;
            geo.autonomous_system_organization
                .clone_from(&self.autonomous_system_organization);
        }
        geo
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    #[serde(rename = "type")]
    pub provider_type: String,
    pub config: Option<serde_yaml::Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            provider_type: PROVIDER_TYPE.into(),
            config: None,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.provider_type == "unknown" {
            bail!("geoip provider type is required");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
pub(crate) struct MaxmindConfig {
    database: Option<DatabaseConfig>,
    geonames: Option<GeoNamesConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
struct DatabaseConfig {
    city: String,
    asn: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default)]
struct GeoNamesConfig {
    cities: String,
    countries: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Names<'a> {
    #[serde(borrow)]
    en: Option<&'a str>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CityRecordCountry<'a> {
    iso_code: Option<&'a str>,
    geoname_id: Option<u32>,
    #[serde(borrow)]
    names: Option<Names<'a>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CityRecordContinent<'a> {
    code: Option<&'a str>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CityRecordCity<'a> {
    geoname_id: Option<u32>,
    #[serde(borrow)]
    names: Option<Names<'a>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CityRecordLocation {
    latitude: Option<f64>,
    longitude: Option<f64>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CityRecord<'a> {
    #[serde(borrow)]
    country: Option<CityRecordCountry<'a>>,
    #[serde(borrow)]
    continent: Option<CityRecordContinent<'a>>,
    #[serde(borrow)]
    city: Option<CityRecordCity<'a>>,
    location: Option<CityRecordLocation>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AsnRecord<'a> {
    autonomous_system_number: Option<u32>,
    autonomous_system_organization: Option<&'a str>,
}

static LOOKUPS: LazyLock<CounterVec> = LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_server_geoip_provider_lookup_ip_total",
        "Total number of lookup by IP requests",
        &["type", "status"],
    )
});

/// `MaxMind` `GeoLite2` city and ASN lookups with optional `GeoNames` centroids for
/// reduced-precision coordinates.
pub struct Provider {
    city: Reader<Vec<u8>>,
    asn: Reader<Vec<u8>>,
    city_coords: Option<HashMap<u32, (f64, f64)>>,
    country_coords: Option<HashMap<u32, (f64, f64)>>,
    continent_coords: HashMap<&'static str, (f64, f64)>,
}

const PROVIDER_TYPE: &str = "maxmind";

fn continent_centroids() -> HashMap<&'static str, (f64, f64)> {
    HashMap::from([
        ("AF", (-8.7832, 34.5085)),
        ("AN", (-82.8628, 135.0000)),
        ("AS", (34.0479, 100.6197)),
        ("EU", (54.5260, 15.2551)),
        ("NA", (54.5260, -105.2551)),
        ("OC", (-22.7359, 140.0188)),
        ("SA", (-8.7832, -55.4915)),
    ])
}

fn load_centroids(
    path: &Path,
    id_col: usize,
    lat_col: usize,
    min_cols: usize,
    skip_comments: bool,
) -> Result<HashMap<u32, (f64, f64)>> {
    let data = std::fs::read_to_string(path).map_err(|e| {
        anyhow!(
            "failed to open GeoNames {}file: {}",
            if skip_comments { "countries " } else { "" },
            xatu_common::config::open_error(path, &e)
        )
    })?;
    let mut out = HashMap::new();
    for line in data.lines() {
        if skip_comments && (line.starts_with('#') || line.trim().is_empty()) {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < min_cols {
            continue;
        }
        let (Ok(id), Ok(lat), Ok(lon)) = (
            fields[id_col].parse::<u32>(),
            fields[lat_col].parse::<f64>(),
            fields[lat_col + 1].parse::<f64>(),
        ) else {
            continue;
        };
        out.insert(id, (lat, lon));
    }
    Ok(out)
}

impl Provider {
    pub fn new(config: &Config) -> Result<Self> {
        let provider_type = config.provider_type.as_str();
        if provider_type == "unknown" {
            bail!("geoip provider type is required");
        }
        if provider_type != PROVIDER_TYPE {
            bail!("geoip provider type {provider_type} is unknown");
        }
        let conf: MaxmindConfig = xatu_common::output::decode(&config.config)?;
        let Some(database) = conf.database else {
            bail!("database is required");
        };
        let mut city_coords = None;
        let mut country_coords = None;
        if let Some(g) = &conf.geonames {
            if !g.cities.is_empty() {
                let coords = load_centroids(Path::new(&g.cities), 0, 4, 6, false)
                    .map_err(|e| anyhow!("failed to load GeoNames cities file: {e}"))?;
                tracing::info!("geoip/provider" = PROVIDER_TYPE, file = %g.cities, cities = coords.len(), "Loaded GeoNames city centroids");
                city_coords = Some(coords);
            }
            if !g.countries.is_empty() {
                let coords = load_centroids(Path::new(&g.countries), 0, 1, 3, true)
                    .map_err(|e| anyhow!("failed to load GeoNames countries file: {e}"))?;
                tracing::info!("geoip/provider" = PROVIDER_TYPE, file = %g.countries, countries = coords.len(), "Loaded GeoNames country centroids");
                country_coords = Some(coords);
            }
        }
        let continent_coords = continent_centroids();
        tracing::info!(
            "geoip/provider" = PROVIDER_TYPE,
            continents = continent_coords.len(),
            "Loaded continent centroids"
        );
        let open = |path: &str| -> Result<Reader<Vec<u8>>> {
            let bytes =
                std::fs::read(path).map_err(|e| xatu_common::config::open_error(Path::new(path), &e))?;
            Ok(Reader::from_source(bytes)?)
        };
        let city = open(&database.city)?;
        let asn = open(&database.asn)?;
        Ok(Self {
            city,
            asn,
            city_coords,
            country_coords,
            continent_coords,
        })
    }

    pub fn lookup_ip(&self, ip: IpAddr, precision: Precision) -> Result<LookupResult> {
        let counter = |status: &str| LOOKUPS.with_label_values(&[PROVIDER_TYPE, status]).inc();
        if precision == Precision::None {
            counter("none");
            return Ok(LookupResult::default());
        }
        let mut result = LookupResult::default();
        let city = self
            .city
            .lookup(ip)
            .and_then(|r| r.decode::<CityRecord<'_>>())
            .inspect_err(|_| counter("error"))?
            .unwrap_or_default();
        let country = city.country.unwrap_or_default();
        let continent = city.continent.unwrap_or_default();
        let c = city.city.unwrap_or_default();
        let location = city.location.unwrap_or_default();
        result.city_name = c.names.and_then(|n| n.en).unwrap_or_default().to_string();
        result.country_name = country.names.and_then(|n| n.en).unwrap_or_default().to_string();
        result.country_code = country.iso_code.unwrap_or_default().to_string();
        result.continent_code = continent.code.unwrap_or_default().to_string();
        let set = |r: &mut LookupResult, coords: Option<&(f64, f64)>| {
            if let Some((lat, lon)) = coords {
                r.latitude = *lat;
                r.longitude = *lon;
            }
        };
        match precision {
            Precision::Full | Precision::None => {
                result.latitude = location.latitude.unwrap_or_default();
                result.longitude = location.longitude.unwrap_or_default();
            }
            Precision::City => {
                let id = c.geoname_id.unwrap_or_default();
                if id > 0 {
                    set(&mut result, self.city_coords.as_ref().and_then(|m| m.get(&id)));
                }
            }
            Precision::Country => {
                result.city_name.clear();
                let id = country.geoname_id.unwrap_or_default();
                if id > 0 {
                    set(&mut result, self.country_coords.as_ref().and_then(|m| m.get(&id)));
                }
            }
            Precision::Continent => {
                result.city_name.clear();
                result.country_name.clear();
                result.country_code.clear();
                if !result.continent_code.is_empty() {
                    let coords = self.continent_coords.get(result.continent_code.as_str()).copied();
                    set(&mut result, coords.as_ref());
                }
            }
        }
        let asn = self
            .asn
            .lookup(ip)
            .and_then(|r| r.decode::<AsnRecord<'_>>())
            .inspect_err(|_| counter("error"))?
            .unwrap_or_default();
        result.autonomous_system_number = asn.autonomous_system_number.unwrap_or_default();
        result.autonomous_system_organization =
            asn.autonomous_system_organization.unwrap_or_default().to_string();
        counter("ok");
        Ok(result)
    }

    pub fn lookup_geo(&self, ip_str: &str) -> Option<Geo> {
        let ip: IpAddr = parse_ip(ip_str)?;
        match self.lookup_ip(ip, Precision::Full) {
            Ok(r) => Some(r.to_geo(true)),
            Err(e) => {
                tracing::warn!(ip = %ip_str, error = %e, "failed to lookup geoip data");
                None
            }
        }
    }
}

/// Parses an IP address the way Go's `net.ParseIP` does (no zones, no brackets).
pub fn parse_ip(s: &str) -> Option<IpAddr> {
    s.parse().ok()
}
