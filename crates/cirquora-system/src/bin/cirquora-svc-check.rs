//! `cirquora-svc-check`: the install-time invariant check of privilege separation, runnable by the
//! installers and by an administrator. Pure file reading, no sockets, no privileges needed beyond reading the files.
//!
//!   cirquora-svc-check config   [--service FILE] [--netd FILE] [--trusted-uid N]
//!   cirquora-svc-check identity engine|controller --uid N [--service FILE] [--netd FILE] [--trusted-uid N]
//!
//! `config`: service.json is valid (roles non-empty, no uid 0, pairwise distinct) and netd.json mirrors it
//! (allowed_uids = controller, engine_uids = engine, disjoint, no interactive user is a helper peer). `identity`:
//! would a process with that uid be accepted as the engine / the controller. Exit 0 = ok, 1 = refused, 2 = usage.
//! Both files must be root-owned (`--trusted-uid` is for tests).

use cirquora_system::service::{
    default_service_config_path, verify_controller_identity, verify_engine_identity, NetdConfigPin,
    ServiceConfig,
};
use std::path::PathBuf;

fn arg(a: &[String], k: &str) -> Option<String> {
    a.iter()
        .position(|x| x == k)
        .and_then(|i| a.get(i + 1))
        .cloned()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let sub = a.first().map(String::as_str).unwrap_or("");
    let trusted: u32 = arg(&a, "--trusted-uid")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let svc_path =
        PathBuf::from(arg(&a, "--service").unwrap_or_else(|| default_service_config_path().into()));
    let run = || -> Result<String, String> {
        let svc = ServiceConfig::load_as(&svc_path, trusted).map_err(|e| e.to_string())?;
        let netd_path = arg(&a, "--netd")
            .map(PathBuf::from)
            .unwrap_or_else(|| svc.netd_config_path());
        let mut pin = NetdConfigPin::new(netd_path);
        pin.trusted_uid = trusted;
        let netd = pin.load_config().map_err(|e| e.to_string())?;
        svc.cross_check_netd(&netd).map_err(|e| e.to_string())?;
        match sub {
            "config" => Ok(format!(
                "OK roles are distinct: engine uids {:?}, controller uids {:?} (helper peers {:?}), interactive users {:?}; helper pin {:?}",
                svc.engine_uids, svc.controller_uids, netd.allowed_uids, svc.user_uids, netd.engine_uids
            )),
            "identity" => {
                let uid: u32 = arg(&a, "--uid").and_then(|s| s.parse().ok()).ok_or("--uid N is required")?;
                let id = cirquora_netd::ProcessIdentity { uid: Some(uid), ..Default::default() };
                match a.get(1).map(String::as_str) {
                    Some("engine") => {
                        use cirquora_system::service::PinSource;
                        verify_engine_identity(&id, &svc, &pin.pin().map_err(|e| e.to_string())?)
                            .map_err(|e| e.to_string())?;
                        Ok(format!("OK uid {uid} is accepted as the engine"))
                    }
                    Some("controller") => {
                        verify_controller_identity(&id, &svc).map_err(|e| e.to_string())?;
                        Ok(format!("OK uid {uid} is accepted as the controller"))
                    }
                    _ => Err("identity engine|controller --uid N".into()),
                }
            }
            _ => Err("usage: cirquora-svc-check config|identity ...".into()),
        }
    };
    if !matches!(sub, "config" | "identity") {
        eprintln!("usage: cirquora-svc-check config|identity engine|controller --uid N [--service FILE] [--netd FILE]");
        std::process::exit(2);
    }
    match run() {
        Ok(m) => println!("{m}"),
        Err(e) => {
            eprintln!("REFUSED {e}");
            std::process::exit(1);
        }
    }
}
