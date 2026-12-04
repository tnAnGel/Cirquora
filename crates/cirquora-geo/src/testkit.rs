//! Tiny synthetic GeoLite2-shaped databases for tests. Never shipped in release builds.

use crate::db::Edition;
use ipnet::IpNet;
use mmdb_writer::Writer;
use serde::Serialize;
use std::time::{Duration, UNIX_EPOCH};

#[derive(Serialize)]
struct Names {
    en: String,
}
#[derive(Serialize)]
struct CountryRec {
    iso_code: String,
    names: Names,
}
#[derive(Serialize)]
struct CountryDb {
    country: CountryRec,
}
#[derive(Serialize)]
struct CityRec {
    names: Names,
}
#[derive(Serialize)]
struct CityDb {
    city: CityRec,
    country: CountryRec,
}
#[derive(Serialize)]
struct AsnDb {
    autonomous_system_number: u32,
    autonomous_system_organization: String,
}

/// `(network, ISO code, country name, city, ASN, organisation)`
pub const RECORDS: &[(&str, &str, &str, &str, u32, &str)] = &[
    (
        "8.8.8.0/24",
        "US",
        "United States",
        "Mountain View",
        15169,
        "GOOGLE",
    ),
    (
        "9.9.9.0/24",
        "US",
        "United States",
        "Berkeley",
        19281,
        "QUAD9-AS-1",
    ),
    (
        "1.1.1.0/24",
        "AU",
        "Australia",
        "Sydney",
        13335,
        "CLOUDFLARENET",
    ),
    // The mock engine's exit range (198.18.0.0/15) so manager tests resolve its exits.
    (
        "198.18.0.0/15",
        "DE",
        "Germany",
        "Frankfurt am Main",
        64512,
        "TEST-NET-ASN",
    ),
    (
        "2001:4860:4860::/48",
        "US",
        "United States",
        "Mountain View",
        15169,
        "GOOGLE",
    ),
];

/// Build a database of `edition` whose metadata says it was built at `build_epoch`.
pub fn build(edition: Edition, build_epoch: u64) -> Vec<u8> {
    build_typed(edition.name(), edition, build_epoch)
}

/// Like [`build`] but with an arbitrary `database_type` string (negative tests).
pub fn build_typed(database_type: &str, edition: Edition, build_epoch: u64) -> Vec<u8> {
    let mut w = Writer::builder(database_type)
        .description(&[("en", "Cirquora test fixture")])
        .build_epoch(UNIX_EPOCH + Duration::from_secs(build_epoch))
        .build();
    for (net, cc, cn, city, asn, org) in RECORDS {
        let net: IpNet = net.parse().unwrap();
        let country = || CountryRec {
            iso_code: (*cc).into(),
            names: Names { en: (*cn).into() },
        };
        match edition {
            Edition::Country => w.insert(net, &CountryDb { country: country() }).unwrap(),
            Edition::City => w
                .insert(
                    net,
                    &CityDb {
                        city: CityRec {
                            names: Names { en: (*city).into() },
                        },
                        country: country(),
                    },
                )
                .unwrap(),
            Edition::Asn => w
                .insert(
                    net,
                    &AsnDb {
                        autonomous_system_number: *asn,
                        autonomous_system_organization: (*org).into(),
                    },
                )
                .unwrap(),
        }
    }
    w.to_bytes().unwrap()
}
