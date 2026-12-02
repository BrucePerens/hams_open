// SPDX-License-Identifier: AGPL-3.0-or-later
//! Band following: a selector (an antenna switch, a band-decoder output or an amplifier's band
//! input) follows the frequency the rig will transmit on, not the receive frequency.
//!
//! The source is `Field::ActiveTxFrequency` of the rig's status-change stream, which is correct in
//! split operation and while keyed (Hamlib issue 138: an amplifier that followed the CAT frequency
//! did not see the transmit frequency). The switch itself goes through [`Station::select`], so the
//! keyed-state interlock still applies: a band change that arrives while the rig is keyed is
//! refused, and the follower tries again on the next event (the unkey is one).

use crate::channel::StationEvent;
use crate::error::StationError;
use crate::model::{ChannelId, Value};
use crate::station::Station;
use futures_core::Stream;
use radioctl_core::op::Field;
use radioctl_core::rig::{Freshness, RigHandle};
use radioctl_core::units::Hz;
use std::future::poll_fn;
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::broadcast;

/// How often a refused or failed switch is tried again when no event of the rig prompts it.
const RETRY: Duration = Duration::from_secs(1);

// [@ANCHOR: radioctl_station_band_follow_band_route]
/// One band: transmit frequencies from `low` to `high` inclusive select `port` of `channel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandRoute {
    /// Lowest frequency of the band.
    pub low: Hz,
    /// Highest frequency of the band.
    pub high: Hz,
    /// The selector channel.
    pub channel: ChannelId,
    /// The way (from 1) to select.
    pub port: u32,
}

// [@ANCHOR: radioctl_station_band_route_for]
/// The first route whose band holds `hz`, or `None` outside every band (the selector is then left alone).
pub fn route_for(routes: &[BandRoute], hz: Hz) -> Option<&BandRoute> {
    routes.iter().find(|r| r.low <= hz && hz <= r.high)
}

// [@ANCHOR: radioctl_station_band_follow_tx_frequency]
/// Follows the rig's transmit frequency until its event stream ends: switches the selector of the
/// matching route, behind the station's interlock, once at start and after every event, and only
/// when the selector is not at the wanted way (so a way another client set is put back). A refused or failed switch is passed to
/// `on_result` and retried on the next event of the rig and every second until it goes through
/// (another rig's unkey is no event of this one).
pub async fn follow_tx_frequency(
    station: &Station,
    rig: &RigHandle,
    routes: &[BandRoute],
    mut on_result: impl FnMut(&BandRoute, &Result<(), StationError>),
) {
    let mut events = rig.events();
    let mut selector_events = station.board().subscribe();
    let mut waiting = false;
    loop {
        let reported = waiting;
        waiting = false;
        if let Ok(hz) = rig.active_tx_frequency(Freshness::Cached).await {
            if let Some(route) = route_for(routes, hz) {
                // What the selector is at now, not what this follower last set: another client may
                // have moved it since.
                let at = station.board().known(&route.channel).ok().flatten();
                if at != Some(Value::Port(route.port)) {
                    let result = station.select(&route.channel, route.port).await;
                    if result.is_err() {
                        waiting = true;
                    }
                    // A refusal that goes on for a whole transmission is reported once.
                    if result.is_ok() || !reported {
                        on_result(route, &result);
                    }
                }
            }
        }
        let next = poll_fn(|cx| Pin::new(&mut events).poll_next(cx));
        // A change of a selector that a route names is another reason to look again (not while a
        // switch is being retried: its own attempts raise such events and would spin the loop).
        let moved = async {
            if waiting {
                std::future::pending::<()>().await;
            }
            loop {
                match selector_events.recv().await {
                    Ok(
                        StationEvent::Commanded { channel, .. }
                        | StationEvent::Confirmed { channel, .. },
                    ) if routes.iter().any(|r| r.channel == channel) => {
                        return;
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => std::future::pending::<()>().await,
                }
            }
        };
        let next = async {
            tokio::select! {
                next = next => Some(next),
                () = moved => None,
            }
        };
        // A refused switch may wait for another rig to unkey, which is no event of this rig, or for
        // an unknown keyed state to become known: look again every RETRY while one is waiting.
        let next = if waiting {
            match tokio::time::timeout(RETRY, next).await {
                Ok(next) => next,
                Err(_) => continue,
            }
        } else {
            next.await
        };
        let Some(next) = next else { continue };
        match next {
            Some(event) => {
                // Only a change that can move the transmit frequency (or the keyed state a refused
                // switch waited for) needs another look.
                let relevant = event
                    .changes
                    .iter()
                    .any(|c| matches!(c.field, Field::ActiveTxFrequency | Field::Ptt));
                if !relevant {
                    continue;
                }
            }
            None => return,
        }
    }
}

// [@ANCHOR: radioctl_station_follow_configured]
/// Starts the follower for the rig named `rig_name` from the station's own `[[band_routes]]`:
/// only the channels that belong to this rig and have not opted out follow (see
/// [`crate::model::StationDef::band_routes_for`]). Returns at once when the rig has no routes.
pub async fn follow_configured(
    station: &Station,
    rig_name: &str,
    rig: &RigHandle,
    on_result: impl FnMut(&BandRoute, &Result<(), StationError>),
) {
    let routes = station.def().band_routes_for(rig_name);
    if routes.is_empty() {
        return;
    }
    follow_tx_frequency(station, rig, &routes, on_result).await;
}
