// SPDX-License-Identifier: AGPL-3.0-or-later
//! Hosting a station in the daemon: the `[station]` section names a station definition file and
//! the driver banks its channels use; the daemon builds the switchboard and the station over them,
//! uses every served rig as a keyed-state source for the station's interlock, and starts one
//! band follower per rig (`radioctl_station::band_follow::follow_configured`) so the selectors
//! named by `[[band_routes]]` follow each rig's `ActiveTxFrequency`. Nothing here opens a
//! transmit gate or keys anything.

use std::collections::HashSet;
use std::sync::Arc;

use radioctl_core::rig::RigHandle;
use radioctl_station::channel::{ChannelDriver, Switchboard, VirtualBank};
use radioctl_station::http_relay::{Family, HttpRelay};
use radioctl_station::model::StationDef;
use radioctl_station::station::{KeyedSource, Station};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::config::{Config, StationConfig, StationDriverKind};

// [@ANCHOR: radioctld_station_load_definition]
/// Reads and validates the station definition of `station` against the rest of `config`: the file
/// parses, every channel's `driver` is a configured `[[station.driver]]`, and every channel's
/// `rig` is a configured `[[rig]]`. Used by `--check` and by the daemon's start.
pub fn load_definition(config: &Config, station: &StationConfig) -> Result<StationDef, String> {
    let text = std::fs::read_to_string(&station.definition)
        .map_err(|e| format!("station: cannot read {}: {e}", station.definition.display()))?;
    let def = StationDef::from_toml(&text).map_err(|e| e.to_string())?;
    for channel in &def.channels {
        if !station.drivers.iter().any(|d| d.name == channel.driver) {
            return Err(format!(
                "station: channel {} uses driver {:?}, which has no [[station.driver]]",
                channel.id.0, channel.driver
            ));
        }
        if let Some(rig) = &channel.rig {
            if !config.rigs.iter().any(|r| &r.name == rig) {
                return Err(format!(
                    "station: channel {} follows rig {rig:?}, which is not a [[rig]]",
                    channel.id.0
                ));
            }
        }
    }
    Ok(def)
}

// [@ANCHOR: radioctld_station_build_driver]
/// The driver a `[[station.driver]]` names. Nothing is sent to the device.
fn build_driver(kind: &StationDriverKind) -> Result<Arc<dyn ChannelDriver>, String> {
    let relay = |family, address: &str, relays| {
        HttpRelay::new(family, address, relays)
            .map(|r| Arc::new(r) as Arc<dyn ChannelDriver>)
            .map_err(|e| e.to_string())
    };
    match kind {
        StationDriverKind::Virtual => Ok(Arc::new(VirtualBank::new())),
        StationDriverKind::Shelly { address, relays } => relay(Family::Shelly, address, *relays),
        StationDriverKind::Tasmota { address, relays } => relay(Family::Tasmota, address, *relays),
    }
}

// [@ANCHOR: radioctld_station_hosted]
/// The station the daemon hosts and the tasks that make its selectors follow the rigs.
pub struct HostedStation {
    /// The station: switchboard, interlock and definition.
    pub station: Arc<Station>,
    followers: Vec<JoinHandle<()>>,
}

impl HostedStation {
    // [@ANCHOR: radioctld_station_start]
    /// Builds the station of `station` over the served rigs (name and handle, in configuration
    /// order) and starts a follower for each rig that has band routes. A failed or refused switch
    /// is reported on stderr and retried by the follower on the rig's next event. Switches nothing
    /// until a rig reports its transmit frequency.
    pub fn start(
        runtime: &Handle,
        config: &Config,
        station: &StationConfig,
        rigs: &[(String, RigHandle)],
    ) -> Result<HostedStation, String> {
        let def = load_definition(config, station)?;
        let mut drivers = Vec::new();
        let mut used = HashSet::new();
        for channel in &def.channels {
            if used.insert(channel.driver.clone()) {
                let config = station
                    .drivers
                    .iter()
                    .find(|d| d.name == channel.driver)
                    .ok_or_else(|| format!("station: no driver {:?}", channel.driver))?;
                drivers.push((channel.driver.clone(), build_driver(&config.kind)?));
            }
        }
        let mut board = Switchboard::new();
        for channel in def.channels.clone() {
            let driver = drivers
                .iter()
                .find(|(name, _)| *name == channel.driver)
                .map(|(_, d)| Arc::clone(d))
                .ok_or_else(|| format!("station: no driver {:?}", channel.driver))?;
            board
                .add_channel(channel, driver)
                .map_err(|e| e.to_string())?;
        }
        let keyed: Vec<Arc<dyn KeyedSource>> = rigs
            .iter()
            .map(|(_, rig)| Arc::new(rig.clone()) as Arc<dyn KeyedSource>)
            .collect();
        let station =
            Arc::new(Station::new(def, Arc::new(board), keyed, None).map_err(|e| e.to_string())?);
        let mut followers = Vec::new();
        for (name, rig) in rigs {
            if station.def().band_routes_for(name).is_empty() {
                continue;
            }
            let (station, name, rig) = (Arc::clone(&station), name.clone(), rig.clone());
            followers.push(runtime.spawn(async move {
                radioctl_station::band_follow::follow_configured(
                    &station,
                    &name,
                    &rig,
                    |route, result| {
                        if let Err(e) = result {
                            eprintln!(
                                "radioctld: rig {name}: selector {} way {}: {e}",
                                route.channel.0, route.port
                            );
                        }
                    },
                )
                .await;
            }));
        }
        Ok(HostedStation { station, followers })
    }

    // [@ANCHOR: radioctld_station_stop]
    /// Stops the followers. The selectors stay where they are.
    pub fn stop(self) {
        for follower in self.followers {
            follower.abort();
        }
    }
}
